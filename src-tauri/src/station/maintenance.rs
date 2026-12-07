use super::{activity_changed, err, lock, Config, Inner};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{num::NonZeroU64, path::Path};
use tauri::{AppHandle, Manager};

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ClearScope {
    History,
    Ports,
    All,
}

const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) struct HistoryCleanup {
    pub(super) days: NonZeroU64,
    since_ms: i64,
}

impl HistoryCleanup {
    fn due(self, now: i64) -> bool {
        let elapsed_days = now.saturating_sub(self.since_ms).max(0) / DAY_MS;
        elapsed_days as u64 >= self.days.get()
    }
}

fn set_schedule(station: &mut Inner, days: Option<NonZeroU64>, now: i64) -> Result<(), String> {
    if station.config.history_cleanup.map(|s| s.days) == days {
        return Ok(());
    }
    let mut config = station.config.clone();
    config.history_cleanup = days.map(|days| HistoryCleanup {
        days,
        since_ms: now,
    });
    station.save(config)
}

#[tauri::command]
pub fn station_set_history_cleanup(app: AppHandle, days: Option<NonZeroU64>) -> Result<(), String> {
    set_schedule(
        &mut *lock(&app)?,
        days,
        chrono::Utc::now().timestamp_millis(),
    )
}

// The webview checks on launch, resume, and while open. The committed timestamp
// also lets it reconcile its local history after an interrupted or missed reply.
#[tauri::command]
pub async fn station_run_due_history_cleanup(app: AppHandle) -> Result<Option<i64>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let now = chrono::Utc::now().timestamp_millis();
        let last = {
            let station = lock(&app)?;
            let last = station.config.last_history_cleanup_ms;
            if !station.config.history_cleanup.is_some_and(|s| s.due(now))
                || !station.config.single_ports_migrated
                || !station.busy.is_empty()
                || station.batch.is_some()
            {
                return Ok(last);
            }
            last
        };
        if crate::hardware_safety::ensure_idle(&app, "定期清理烧录记录").is_err() {
            return Ok(last);
        }
        let safety = app.state::<crate::hardware_safety::HardwareSafetyState>();
        let Ok(_guard) = safety.try_begin("设置", "定期清理烧录记录", "烧录工作台")
        else {
            return Ok(last);
        };
        let workbench = app
            .path()
            .app_data_dir()
            .map_err(err)?
            .join("workbench.sqlite");
        let mut station = lock(&app)?;
        // The interval or active batch may have changed while acquiring the guard.
        if run_due_cleanup(&mut station, &workbench, now)? {
            activity_changed(&app);
        }
        Ok(station.config.last_history_cleanup_ms)
    })
    .await
    .map_err(err)?
}

fn run_due_cleanup(station: &mut Inner, workbench: &Path, now: i64) -> Result<bool, String> {
    let Some(mut schedule) = station.config.history_cleanup.filter(|s| s.due(now)) else {
        return Ok(false);
    };
    if !station.busy.is_empty() || station.batch.is_some() || !station.config.single_ports_migrated
    {
        return Ok(false);
    }
    let mut config = station.config.clone();
    schedule.since_ms = now;
    config.history_cleanup = Some(schedule);
    config.last_history_cleanup_ms = Some(now);
    clear_history(station, workbench, config, true)?;
    Ok(true)
}

#[tauri::command]
pub async fn station_clear_user_data(app: AppHandle, scope: ClearScope) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::hardware_safety::ensure_idle(&app, "清理烧录数据")?;
        let safety = app.state::<crate::hardware_safety::HardwareSafetyState>();
        let _guard = safety.try_begin("设置", "清理烧录数据", "烧录工作台")?;
        let workbench = app
            .path()
            .app_data_dir()
            .map_err(err)?
            .join("workbench.sqlite");
        clear_data(&mut *lock(&app)?, &workbench, scope)?;
        activity_changed(&app);
        Ok(())
    })
    .await
    .map_err(err)?
}

fn clear_data(station: &mut Inner, workbench: &Path, scope: ClearScope) -> Result<(), String> {
    if !station.busy.is_empty() || station.batch.is_some() {
        return Err("请先结束当前烧录任务或批次。".into());
    }
    let mut config = Config {
        single_ports_migrated: true,
        usb_recipes_migrated: true,
        ..station.config.clone()
    };
    if scope != ClearScope::History {
        config.ports.clear();
        config.device_flash_grants.clear();
    }
    if scope == ClearScope::Ports {
        return station.save(config);
    }
    if scope == ClearScope::All {
        config.recipes.clear();
        config.named_recipes.clear();
        config.wizard_usb_recipes.clear();
        config.templates.clear();
        config.last_product.clear();
        config.batch_capacity = None;
    }

    clear_history(station, workbench, config, false)?;
    station.last_client = None;
    station.last_rejection = None;
    Ok(())
}

fn clear_history(
    station: &mut Inner,
    workbench: &Path,
    config: Config,
    flash_only: bool,
) -> Result<(), String> {
    // A dedicated connection keeps ATTACH local to this operation. Hold the station
    // lock until both journals and the in-memory port grants reflect the commit.
    let path = station.db.path().ok_or("找不到烧录数据库")?;
    let mut db =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(err)?;
    db.execute(
        "ATTACH DATABASE ?1 AS wb",
        [workbench.to_str().ok_or("任务数据库路径无效")?],
    )
    .map_err(err)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let active: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE finished IS NULL)
         OR EXISTS(SELECT 1 FROM wb.task_history WHERE status IN ('running','pending','queued'))",
            [],
            |row| row.get(0),
        )
        .map_err(err)?;
    if active {
        return Err("请等待当前任务结束后再清理记录。".into());
    }
    tx.execute_batch("CREATE TEMP TABLE cleared_tasks(task_id TEXT PRIMARY KEY)")
        .map_err(err)?;
    tx.execute(
        "INSERT INTO cleared_tasks SELECT task_id FROM wb.task_history
         WHERE NOT ?1 OR kind IN ('flash','workflow') OR task_id IN (SELECT native FROM jobs WHERE native IS NOT NULL)",
        [flash_only],
    ).map_err(err)?;
    tx.execute(
        "DELETE FROM wb.workflow_steps WHERE NOT ?1 OR task_id IN cleared_tasks",
        [flash_only],
    )
    .map_err(err)?;
    tx.execute_batch(
        "DELETE FROM progress;
         DELETE FROM jobs;
         DELETE FROM wb.controller_actions WHERE task_id IN cleared_tasks;
         DELETE FROM wb.firmware_records WHERE kind IN ('flash_context','acceptance');
         UPDATE wb.firmware_records SET payload=json_set(payload,'$.taskIds',json('[]'))
             WHERE kind='candidate' AND json_array_length(payload,'$.taskIds')>0;
         DELETE FROM wb.task_history WHERE task_id IN cleared_tasks;",
    )
    .map_err(err)?;
    tx.execute(
        "INSERT OR REPLACE INTO settings(id,data) VALUES(1,?)",
        [serde_json::to_string(&config).map_err(err)?],
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    station.config = config;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        station::{Port, Recipe, Station},
        workbench::WorkbenchState,
    };
    use serde_json::json;

    #[test]
    fn cleanup_scopes_persist_and_can_be_retried() {
        for scope in [ClearScope::History, ClearScope::Ports, ClearScope::All] {
            let dir = tempfile::tempdir().unwrap();
            let wb_path = dir.path().join("workbench.sqlite");
            let wb = WorkbenchState::open(&wb_path).unwrap();
            let db = wb.db.lock().unwrap();
            db.execute_batch("INSERT INTO task_history(task_id,kind,status,started_at,finished_at) VALUES('task','flash','success',1,2);
                INSERT INTO workflow_steps(task_id,step_name,status,started_at) VALUES('task','write','success',1);
                INSERT INTO firmware_records VALUES('task','flash_context','board','{}',1,1);").unwrap();
            let station_path = dir.path().join("station.sqlite");
            let station = Station::open(&station_path).unwrap();
            let mut s = station.0.lock().unwrap();
            s.config.ports.insert(
                "port".into(),
                Port {
                    agent_flash: true,
                    ..Port::default()
                },
            );
            let recipe: Recipe = serde_json::from_value(json!({"name":"board","model":"RK3576","medium":"eMMC","kind":"openrockcli","image":"firmware.img","options":{}})).unwrap();
            s.config.recipes.insert("board".into(), recipe);
            s.config.mcp_lan_enabled = true;
            s.db.execute_batch("INSERT INTO jobs(id,port,product,actor,image,started,finished,status) VALUES('job','port','board','agent','firmware.img',1,2,'success');
                INSERT INTO progress VALUES('job',100,'done');").unwrap();
            for _ in 0..2 {
                clear_data(&mut s, &wb_path, scope).unwrap();
            }
            let reopened = Station::open(&station_path).unwrap();
            let s = reopened.0.lock().unwrap();
            assert!(s.config.single_ports_migrated && s.config.mcp_lan_enabled);
            assert_eq!(
                s.config.ports.get("port").is_some_and(|p| p.agent_flash),
                scope == ClearScope::History
            );
            assert_eq!(
                s.config.recipes.contains_key("board"),
                scope != ClearScope::All
            );
            for (db, table) in [
                (&s.db, "jobs"),
                (&s.db, "progress"),
                (&*db, "task_history"),
                (&*db, "workflow_steps"),
                (&*db, "firmware_records"),
            ] {
                let count: i64 = db
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                    .unwrap();
                assert_eq!(count, i64::from(scope == ClearScope::Ports));
            }
        }
    }

    #[test]
    fn schedule_waits_for_the_saved_interval_and_only_clears_flash_records() {
        let dir = tempfile::tempdir().unwrap();
        let wb_path = dir.path().join("workbench.sqlite");
        let wb = WorkbenchState::open(&wb_path).unwrap();
        let db = wb.db.lock().unwrap();
        db.execute_batch("INSERT INTO task_history(task_id,kind,status,started_at)
            VALUES ('flash-1','flash','success',1),('flow','workflow','failed',1),('build','build','success',1);
            INSERT INTO workflow_steps(task_id,step_name,status,started_at)
            VALUES('flow','flash','failed',1),('build','compile','success',1);").unwrap();
        let path = dir.path().join("station.sqlite");
        let station = Station::open(&path).unwrap();
        let days = NonZeroU64::new(13);
        let first = DAY_MS;
        let due = first + 13 * DAY_MS;
        {
            let mut s = station.0.lock().unwrap();
            s.config.single_ports_migrated = true;
            s.config.ports.insert(
                "USB".into(),
                Port {
                    agent_flash: true,
                    ..Default::default()
                },
            );
            let recipe =
                serde_json::from_value(json!({"name":"board","model":"RK3576","medium":"eMMC",
                "kind":"openrockcli","image":"board.img","options":{"loaderPath":"loader.bin"}}))
                .unwrap();
            s.config.recipes.insert("board".into(), recipe);
            assert!(!run_due_cleanup(&mut s, &wb_path, due).unwrap());
            set_schedule(&mut s, days, first).unwrap();
            set_schedule(&mut s, days, due - 2).unwrap();
            assert!(!run_due_cleanup(&mut s, &wb_path, due - 1).unwrap());
        }
        let reopened = Station::open(&path).unwrap();
        let mut s = reopened.0.lock().unwrap();
        s.busy.insert("USB".into());
        assert!(!run_due_cleanup(&mut s, &wb_path, due).unwrap());
        s.busy.clear();
        db.execute_batch(
            "CREATE TRIGGER fail_cleanup BEFORE DELETE ON task_history
            BEGIN SELECT RAISE(ABORT,'test failure'); END;",
        )
        .unwrap();
        assert!(run_due_cleanup(&mut s, &wb_path, due).is_err());
        assert_eq!(s.config.last_history_cleanup_ms, None);
        db.execute_batch("DROP TRIGGER fail_cleanup;").unwrap();
        assert!(run_due_cleanup(&mut s, &wb_path, due).unwrap());
        assert!(!run_due_cleanup(&mut s, &wb_path, due + 1).unwrap());
        assert_eq!(s.config.last_history_cleanup_ms, Some(due));
        for table in ["task_history", "workflow_steps"] {
            let ids: String = db
                .query_row(
                    &format!("SELECT group_concat(task_id) FROM {table}"),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(ids, "build");
        }
        assert!(s.config.ports["USB"].agent_flash);
        assert_eq!(s.config.recipes["board"].image, "board.img");
        assert_eq!(
            s.config.recipes["board"].options["loaderPath"],
            "loader.bin"
        );
        set_schedule(&mut s, NonZeroU64::new(1), due + 1).unwrap();
        assert!(!run_due_cleanup(&mut s, &wb_path, due + DAY_MS).unwrap());
        assert!(run_due_cleanup(&mut s, &wb_path, due + DAY_MS + 1).unwrap());
        set_schedule(&mut s, None, due + DAY_MS + 2).unwrap();
        assert!(!run_due_cleanup(&mut s, &wb_path, i64::MAX).unwrap());
    }

    #[test]
    fn busy_or_failed_cleanup_preserves_data_and_grants() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workbench.sqlite");
        let wb = WorkbenchState::open(&path).unwrap();
        let db = wb.db.lock().unwrap();
        let station = Station::open(&dir.path().join("station.sqlite")).unwrap();
        let mut s = station.0.lock().unwrap();
        s.config.ports.insert("port".into(), Port::default());
        s.busy.insert("port".into());
        assert!(clear_data(&mut s, &path, ClearScope::Ports).is_err());
        s.busy.clear();
        s.db.execute("INSERT INTO jobs(id,port,product,actor,image,started,finished,status) VALUES('job','port','board','manual','a.img',1,2,'success')", []).unwrap();
        db.execute_batch("INSERT INTO task_history(task_id,kind,status,started_at) VALUES('task','flash','running',1);").unwrap();
        assert!(clear_data(&mut s, &path, ClearScope::All).is_err());
        db.execute_batch("UPDATE task_history SET status='success';
            CREATE TRIGGER fail_delete BEFORE DELETE ON task_history BEGIN SELECT RAISE(ABORT,'test failure'); END;").unwrap();
        assert!(clear_data(&mut s, &path, ClearScope::All).is_err());
        assert!(s.config.ports.contains_key("port"));
        let jobs: i64 =
            s.db.query_row("SELECT count(*) FROM jobs", [], |r| r.get(0))
                .unwrap();
        assert_eq!(jobs, 1);
    }
}
