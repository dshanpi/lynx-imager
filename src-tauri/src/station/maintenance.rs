use super::{activity_changed, err, lock, Config, Inner};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde::Deserialize;
use std::path::Path;
use tauri::{AppHandle, Manager};

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ClearScope {
    History,
    Ports,
    All,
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
        ..station.config.clone()
    };
    if scope != ClearScope::History {
        config.ports.clear();
    }
    if scope == ClearScope::Ports {
        return station.save(config);
    }
    if scope == ClearScope::All {
        config.recipes.clear();
        config.templates.clear();
        config.last_product.clear();
        config.batch_capacity = None;
    }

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
    tx.execute_batch(
        "DELETE FROM progress;
         DELETE FROM jobs;
         DELETE FROM wb.workflow_steps;
         DELETE FROM wb.controller_actions WHERE task_id IN (SELECT task_id FROM wb.task_history);
         DELETE FROM wb.firmware_records WHERE kind IN ('flash_context','acceptance');
         UPDATE wb.firmware_records SET payload=json_set(payload,'$.taskIds',json('[]'))
             WHERE kind='candidate' AND json_array_length(payload,'$.taskIds')>0;
         DELETE FROM wb.task_history;",
    )
    .map_err(err)?;
    tx.execute(
        "INSERT OR REPLACE INTO settings(id,data) VALUES(1,?)",
        [serde_json::to_string(&config).map_err(err)?],
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    station.config = config;
    station.last_client = None;
    station.last_rejection = None;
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
