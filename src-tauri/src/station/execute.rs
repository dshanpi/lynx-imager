use super::*;
use crate::workbench::flasher::{self, FlashAuditActor};
use std::{
    fs::{File, OpenOptions},
    time::Duration,
};

pub(super) fn pin(path: &str) -> Result<File, String> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(1);
    }
    let f = opts.open(path).map_err(|e| format!("{path}: {e}"))?;
    if !f.metadata().map_err(err)?.is_file() {
        return Err("镜像必须是普通文件".into());
    }
    Ok(f)
}
pub(super) fn inputs(r: &Recipe, image: &str) -> Result<Vec<File>, String> {
    let mut files = vec![pin(image)?];
    if let Some(path) = r.options["loaderPath"].as_str().filter(|p| !p.is_empty()) {
        files.push(pin(path)?);
    }
    if let Some(deps) = r
        .options
        .pointer("/vendorSetup/dependencies")
        .and_then(Value::as_array)
    {
        for d in deps {
            if let Some(path) = d.get("path").and_then(Value::as_str) {
                let resolved = Path::new(image)
                    .parent()
                    .unwrap_or(Path::new(""))
                    .join(path);
                files.push(pin(resolved.to_str().ok_or("依赖路径编码无效")?)?);
            }
        }
    }
    Ok(files)
}
#[derive(Clone)]
struct Job {
    id: String,
    batch: Option<String>,
    port: String,
    binding: String,
    physical: String,
    recipe: Recipe,
    image: String,
    actor: &'static str,
    batch_digest: Option<String>,
    batch_card: Option<crate::imager_card::Card>,
    batch_card_image: Option<crate::imager_card::Image>,
    reviewed_device: Option<devices::LiveTarget>,
}
impl Job {
    fn progress(&self, app: &AppHandle, pct: Option<f64>, phase: &str) {
        progress(
            app,
            &self.id,
            &self.port,
            self.batch.as_deref(),
            pct,
            phase,
            self.actor == "agent",
        );
    }
}
pub(super) fn submit(
    app: &AppHandle,
    port: &str,
    image: Option<String>,
    actor: &'static str,
    batch: Option<(&str, &Recipe)>,
) -> Result<String, String> {
    let job = claim(&mut *lock(app)?, port, image, actor, batch)?;
    Ok(dispatch_job(app, job))
}

fn dispatch_job(app: &AppHandle, job: Job) -> String {
    let id = job.id.clone();
    if job.actor == "agent" {
        activity_changed(app);
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let ctx = app.clone();
        let request = job.clone();
        let result = tauri::async_runtime::spawn(async move { run(&ctx, &request).await })
            .await
            .map_err(err)
            .and_then(|result| result);
        if let Ok(mut s) = lock(&app) {
            let (status, detail) = match &result {
                Ok(_) => ("success", ""),
                Err(e) => ("failed", e.as_str()),
            };
            if let Err(e) = s.db.execute(
                "UPDATE jobs SET finished=unixepoch(),status=?,detail=? WHERE id=?",
                params![status, detail, job.id],
            ) {
                log::error!("station job result: {e}");
            }
            if job.batch.is_none() {
                s.busy.remove(&job.port);
            }
            if job.reviewed_device.is_some() {
                s.device_targets.remove(&job.binding);
            }
            if let Ok(options) = &result {
                let mut config = s.config.clone();
                if remember_success(&mut config, &job, options) {
                    if let Err(e) = s.save(config) {
                        log::warn!("Could not save the successful flash profile: {e}");
                    }
                }
            }
            if let Some(b) = s
                .batch
                .as_mut()
                .filter(|b| Some(&b.id) == job.batch.as_ref())
            {
                if let Some(slot) = b.slots.get_mut(&job.port) {
                    slot.status = status.into();
                    slot.detail = detail.to_owned();
                    slot.absent_since = None;
                }
            }
        };
        if job.actor == "agent" {
            activity_changed(&app);
        }
    });
    id
}

fn remember_success(config: &mut Config, job: &Job, options: &Value) -> bool {
    let Some(current) = config.recipes.get_mut(&job.recipe.name) else { return false };
    if !current.same_flash_settings(&job.recipe) {
        return false;
    }
    // An Agent's explicit image override is authorized for that socket and job only.
    let can_remember = job.actor == "manual" || job.image == job.recipe.image;
    let changed = can_remember && current.candidate_id.is_none()
        && current.use_successful_image(&job.image, options);
    if job.reviewed_device.is_some() && job.actor == "manual" && job.image == job.recipe.image
        && single::record_port(config, &job.recipe.name, &job.physical, &job.binding, single::PortEvidence::LiveFlash)
    {
        single::associate_pending(config);
        return true;
    }
    changed
}
fn progress(
    app: &AppHandle,
    id: &str,
    port: &str,
    batch: Option<&str>,
    pct: Option<f64>,
    phase: &str,
    agent: bool,
) {
    if let Ok(mut s) = lock(app) {
        if let Err(e) = s.db.execute(
            "INSERT OR REPLACE INTO progress(job,percent,phase) VALUES(?,?,?)",
            params![id, pct, phase],
        ) {
            log::warn!("progress: {e}")
        }
        if let Some(slot) = s
            .batch
            .as_mut()
            .filter(|b| Some(b.id.as_str()) == batch)
            .and_then(|b| b.slots.get_mut(port))
        {
            slot.progress = pct;
            slot.detail = phase.to_owned()
        }
    }
    if agent {
        activity_changed(app);
    }
}
pub(crate) fn card_progress(app: &AppHandle, location: &str, pct: f64, phase: &str) {
    let current = lock(app).ok().and_then(|s| {
        let key = format!("location:{location}");
        let batch_port = s.batch.as_ref().and_then(|batch| {
            let (name, _) = batch.slots.iter()
                .find(|(_, slot)| slot.status == "running" && slot.physical == key)?;
            Some((name, Some(batch.id.as_str())))
        });
        let (port, batch) = batch_port.or_else(|| {
            let (name, _) = s.config.ports.iter()
                .find(|(name, port)| s.busy.contains(*name) && port.physical == key)?;
            Some((name, None))
        })?;
        s.db.query_row(
            "SELECT id,actor FROM jobs WHERE port=? AND batch IS ? AND finished IS NULL ORDER BY rowid DESC LIMIT 1",
            params![port, batch],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_,String>(1)?)),
        )
        .ok()
        .map(|(id, actor)| (id, port.to_owned(), batch.map(str::to_owned), actor == "agent"))
    });
    if let Some((id, port, batch, agent)) = current {
        progress(app, &id, &port, batch.as_deref(), Some(pct), phase, agent)
    }
}
fn claim(
    s: &mut Inner,
    port: &str,
    image: Option<String>,
    actor: &'static str,
    batch: Option<(&str, &Recipe)>,
) -> Result<Job, String> {
    let (r, binding, physical, batch_digest, batch_card, batch_card_image) =
        if let Some((id, pinned)) = batch {
            let b = s
                .batch
                .as_ref()
                .filter(|b| b.id == id && b.recipe == pinned.name && b.accepting)
                .ok_or("批次已停止")?;
            let slot = b
                .slots
                .get(port)
                .filter(|slot| slot.status == "queued")
                .ok_or("烧录位未等待烧录")?;
            if s.config.ports.iter().any(|(name, p)| {
                (!p.enabled || s.busy.contains(name))
                    && (p.physical == slot.physical || p.matches_binding(&slot.binding))
            }) {
                return Err("目标端口已停用或被占用".into());
            }
            (
                pinned,
                slot.binding.clone(),
                slot.physical.clone(),
                b.image_sha.clone(),
                slot.card.clone(),
                b.card_image.clone(),
            )
        } else {
            let p = s.config.ports.get(port).ok_or("未知端口")?;
            if !p.enabled || (actor == "agent" && !p.agent_flash) {
                return Err("此端口尚未启用或授权烧录".into());
            }
            if s.busy.contains(port) {
                return Err("端口任务尚未结束".into());
            }
            if s.reserved(port) {
                return Err("端口属于工厂批次".into());
            }
            let binding = p
                .routes
                .get(&p.selected)
                .cloned()
                .ok_or("此产品未绑定该端口")?;
            let recipe = s.config.recipes.get(&p.selected).ok_or("未选择有效产品")?;
            (recipe, binding, p.physical.clone(), None, None, None)
        };
    let r = r.clone();
    if s.device_targets
        .iter()
        .any(|(key, path)| key == &binding || path == &physical)
    {
        return Err("所选设备正在烧录".into());
    }
    record_job(
        s,
        Job {
            id: format!("job-{:032x}", rand::random::<u128>()),
            port: port.to_owned(),
            batch: batch.map(|(id, _)| id.to_owned()),
            image: image.unwrap_or_else(|| r.image.clone()),
            recipe: r,
            binding,
            physical,
            actor,
            batch_digest,
            batch_card,
            batch_card_image,
            reviewed_device: None,
        },
    )
}

pub(super) async fn submit_device(
    app: &AppHandle,
    recipe: Recipe,
    target: devices::LiveTarget,
    image: Option<String>,
    actor: &'static str,
    lifetime: Option<&tokio_util::sync::CancellationToken>,
) -> Result<String, String> {
    // Scan outside the station lock, then recheck consent and ownership inside it.
    let ctx = app.clone();
    let saved = {
        let s = lock(app)?;
        if recipe.kind == "card" || s.config.recipes.get(&recipe.name) != Some(&recipe) {
            return Err("设备配置已变化，请重新选择".into());
        }
        recipe.clone()
    };
    let found = tauri::async_runtime::spawn_blocking(move || discover(&ctx, &saved))
        .await
        .map_err(err)??;
    target.validate(&recipe, &found, actor == "agent")?;
    let job = {
        let mut s = lock(app)?;
        if lifetime.is_some_and(|token| token.is_cancelled()) {
            return Err("MCP 连接已关闭".into());
        }
        let safety = app.state::<crate::hardware_safety::HardwareSafetyState>();
        if safety.conflicts(&usb_resource(&target.key)) || safety.conflicts(&usb_resource(&target.physical)) {
            return Err("所选设备正在执行硬件任务".into());
        }
        claim_device(&mut s, recipe, target, image, actor)?
    };
    Ok(dispatch_job(app, job))
}

fn claim_device(
    s: &mut Inner,
    recipe: Recipe,
    target: devices::LiveTarget,
    image: Option<String>,
    actor: &'static str,
) -> Result<Job, String> {
    if recipe.kind == "card" || s.config.recipes.get(&recipe.name) != Some(&recipe) {
        return Err("设备配置已变化，请重新选择".into());
    }
    if actor == "agent"
        && (!s.config.device_flash_grants.contains(&recipe.name)
            || image.as_ref().is_some_and(|i| i != &recipe.image))
    {
        return Err("请在「选择烧录设备」中授权此型号配置，并使用配置中保存的镜像".into());
    }
    let key = &target.key;
    let path = &target.physical;
    if s.batch
        .as_ref()
        .is_some_and(|b| b.reserves_location(key, path))
        || s.device_targets.iter().any(|(k, p)| k == key || p == path)
    {
        return Err("所选设备已被占用".into());
    }
    let mut port = path.clone();
    for (name, wiring) in &s.config.ports {
        if wiring.physical == *path || wiring.matches_binding(key) {
            if !wiring.enabled || s.busy.contains(name) || wiring.physical != *path {
                return Err("所选设备的接线已停用、已变化或正在使用".into());
            }
            port = name.clone();
        }
    }
    if s.busy.contains(&port) {
        return Err("所选设备已被占用".into());
    }
    record_job(
        s,
        Job {
            id: format!("job-{:032x}", rand::random::<u128>()),
            port,
            batch: None,
            image: image.unwrap_or_else(|| recipe.image.clone()),
            recipe,
            binding: key.clone(),
            physical: path.clone(),
            actor,
            batch_digest: None,
            batch_card: None,
            batch_card_image: None,
            reviewed_device: Some(target),
        },
    )
}

fn record_job(s: &mut Inner, job: Job) -> Result<Job, String> {
    if !Path::new(&job.image).is_absolute() {
        return Err("镜像须使用本机绝对路径".into());
    }
    s.db.execute("INSERT INTO jobs(id,batch,port,product,actor,image,started,status) VALUES(?,?,?,?,?,?,unixepoch(),'running')",params![job.id,job.batch,job.port,job.recipe.name,job.actor,job.image]).map_err(err)?;
    if job.batch.is_some() {
        let slot = s
            .batch
            .as_mut()
            .and_then(|b| b.slots.get_mut(&job.port))
            .expect("claimed batch slot");
        slot.status = "running".into();
    } else {
        s.busy.insert(job.port.clone());
    }
    if job.reviewed_device.is_some() {
        s.device_targets
            .insert(job.binding.clone(), job.physical.clone());
    }
    Ok(job)
}

async fn run(app: &AppHandle, j: &Job) -> Result<Value, String> {
    j.progress(app, None, "检查镜像与依赖文件");
    let mut r = j.recipe.clone();
    let image = j.image.clone();
    let development = j.batch.is_none();
    let (mut pins, sha, options) = if let Some(sha) = &j.batch_digest {
        (vec![], sha.clone(), r.options)
    } else {
        tauri::async_runtime::spawn_blocking(move || {
            let source = pin(&image)?;
            if development
                && r.options
                    .pointer("/vendorSetup/route")
                    .and_then(Value::as_str)
                    == Some("nxp-uuu")
            {
                r.options["vendorSetup"]["dependencies"] =
                    flasher::vendor_image::current_uuu_dependencies(Path::new(&image))?;
            }
            let mut pins = inputs(&r, &image)?;
            pins.push(source);
            let sha = crate::file::hash_reader(&mut pins[0]).map_err(err)?.sha256;
            Ok::<_, String>((pins, sha, r.options))
        })
        .await
        .map_err(err)??
    };
    lock(app)?
        .db
        .execute("UPDATE jobs SET sha=? WHERE id=?", params![sha, j.id])
        .map_err(err)?;
    j.progress(app, None, "检测目标 USB 口");
    if j.recipe.kind == "card" {
        let c = if let Some(card) = &j.batch_card {
            card.clone()
        } else {
            let mut cards = crate::imager_card::imager_card_list()
                .await?
                .into_iter()
                .filter(|c| format!("location:{}", c.location) == j.binding);
            let c = cards.next().ok_or("绑定的读卡器未连接")?;
            if cards.next().is_some() {
                return Err("同一端口存在多张卡，无法确定目标".into());
            }
            c
        };
        let image = if let Some(image) = &j.batch_card_image {
            image.clone()
        } else {
            crate::imager_card::imager_card_image(j.image.clone()).await?
        };
        crate::imager_card::write_authorized(app.clone(), c, image).await?;
        return Ok(options);
    }
    let app2 = app.clone();
    let r = j.recipe.clone();
    let binding = j.binding.clone();
    let physical = j.physical.clone();
    let image = j.image.clone();
    let actor = match j.actor {
        "agent" => FlashAuditActor::Gateway,
        "factory" => FlashAuditActor::Workflow,
        _ => FlashAuditActor::User,
    };
    let successful_options = options.clone();
    let scan_app = app.clone();
    let scan_recipe = r.clone();
    let unique = tauri::async_runtime::spawn_blocking(move || discover(&scan_app, &scan_recipe))
        .await
        .map_err(err)??;
    if let Some(target) = &j.reviewed_device {
        target.validate(&r, &unique, j.actor == "agent")?;
    }
    if unique
        .iter()
        .filter(|v| v.key == binding || v.physical == physical)
        .count()
        != 1
        || !unique.iter().any(|v| {
            v.key == binding && v.physical == physical && (j.batch.is_none() || v.batch_eligible)
        })
    {
        return Err("设备未在已授权的物理口唯一出现，已停止任务".into());
    }
    let native = if let Some(candidate) = r.candidate_id.as_ref().filter(|_| image == r.image) {
        let wb = app.state::<Arc<WorkbenchState>>();
        let device = template(app, &r)?;
        let ctx = app.clone();
        let wb2 = wb.inner().clone();
        let source_id = candidate.clone();
        let selected = binding.clone();
        let path = image.clone();
        let scoped = tauri::async_runtime::spawn_blocking(move || {
            crate::workbench::firmware_lifecycle::station_candidate(
                &ctx, &wb2, &device, &source_id, &selected, &path,
            )
        })
        .await
        .map_err(err)??;
        let id = scoped.device_id;
        pins.push(pin(&scoped.image_path)?);
        pins.push(pin(&scoped.loader_path)?);
        let ticket = crate::workbench::firmware_lifecycle::workbench_firmware_prepare(
            wb.clone(),
            id,
            scoped.id,
            "reboot".into(),
        )
        .await?;
        crate::workbench::firmware_lifecycle::start_confirmed(
            app.clone(),
            wb,
            id,
            ticket.id,
            true,
            Some((actor, binding, scoped.image_path)),
            None,
        )
        .await
        .or_else(|e| {
            if let Some(task) = e
                .strip_prefix("FIRMWARE_TASK_STARTED_RECORD_FAILED:")
                .and_then(|s| s.strip_suffix(":DO_NOT_RETRY"))
            {
                log::error!("{e}");
                Ok(task.to_owned())
            } else {
                Err(e)
            }
        })?
    } else {
        tauri::async_runtime::spawn_blocking(move || {
            let wb = app2.state::<Arc<WorkbenchState>>().inner().clone();
            let mut device = if r.device_id.is_some() {
                template(&app2, &r)?
            } else {
                target_for(&app2, &r, &binding)?
            };
            if device.flasher_kind != r.kind {
                return Err("已保存的烧录器配置发生变化".into());
            }
            if device.usb_binding != binding {
                // A template's serial/power side channels belong to its original board.
                let db = wb.db.lock().map_err(err)?;
                let mut target = storage::basic_flash_target(
                    &db,
                    &r.name,
                    &device.chip_vendor,
                    &device.flasher_kind,
                    &device.flasher_path,
                    &binding,
                )
                .map_err(err)?;
                target.flasher_args = device.flasher_args;
                device = target;
            }
            let mut options = options;
            if let Some(k) = options.pointer_mut("/vendorSetup/targetKey") {
                *k = json!(binding)
            }
            let options = serde_json::from_value(options).map_err(err)?;
            let args = flasher::reviewed_args(&app2, &device, &image, options)?;
            flasher::start_resolved_flash(
                device.id.ok_or("缺少设备编号")?,
                device,
                image,
                args,
                app2,
                &wb,
                actor,
                Default::default(),
            )
        })
        .await
        .map_err(err)??
    };
    if let Err(e) = lock(app).and_then(|s| {
        s.db.execute("UPDATE jobs SET native=? WHERE id=?", params![native, j.id])
            .map_err(err)
    }) {
        log::error!("Unable to link running flash task {native}: {e}");
    }
    let mut previous = None;
    loop {
        let result = (|| {
            let wb = app.state::<Arc<WorkbenchState>>();
            let db = wb.db.lock().map_err(err)?;
            storage::task_by_id(&db, &native)
                .map_err(err)?
                .ok_or_else(|| "未找到底层任务".to_owned())
        })();
        let task = match result {
            Ok(t) => t,
            Err(e) => {
                let safety = app.state::<crate::hardware_safety::HardwareSafetyState>();
                if !safety.conflicts(&usb_resource(&j.physical)) && !safety.conflicts(&usb_resource(&j.binding)) {
                    return Err(e);
                }
                j.progress(app, None, &format!("等待底层任务状态 · {e}"));
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let update = (task.progress_pct, task.phase.clone());
        if previous.as_ref() != Some(&update) {
            j.progress(app, update.0, &update.1);
            previous = Some(update)
        }
        if task.status == "success" {
            return Ok(successful_options);
        }
        if !matches!(task.status.as_str(), "running" | "queued" | "pending") {
            return Err(if task.error.is_empty() {
                task.status
            } else {
                task.error
            });
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
#[derive(Deserialize)]
pub struct ReviewedTarget {
    recipe: Recipe,
    binding: String,
}

impl ReviewedTarget {
    fn validate(&self, state: &Inner, name: &str) -> Result<(), String> {
        let port = state
            .config
            .ports
            .get(name)
            .ok_or("端口已移除，请重新选择")?;
        if port.selected != self.recipe.name
            || port.routes.get(&port.selected) != Some(&self.binding)
            || state.config.recipes.get(&port.selected) != Some(&self.recipe)
        {
            return Err("端口绑定或产品配置已变化，请重新核对写入目标".into());
        }
        Ok(())
    }
}

#[tauri::command]
pub fn station_flash(
    app: AppHandle,
    port: String,
    image: Option<String>,
    expected: Option<ReviewedTarget>,
) -> Result<String, String> {
    let job = {
        let mut state = lock(&app)?;
        if let Some(reviewed) = expected {
            reviewed.validate(&state, &port)?;
        }
        claim(&mut state, &port, image, "manual", None)?
    };
    Ok(dispatch_job(&app, job))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(db: &Path, image: &Path) -> Station {
        let station = Station::open(db).unwrap();
        let mut state = station.0.lock().unwrap();
        let mut config = Config::default();
        for name in ["T113", "V861"] {
            config.recipes.insert(
                name.into(),
                Recipe {
                    name: name.into(),
                    model: name.into(),
                    chip_model: None,
                    medium: "eMMC".into(),
                    kind: "openixcli".into(),
                    image: image.to_string_lossy().into_owned(),
                    device_id: None,
                    candidate_id: None,
                    options: json!({"systemType":"vendor"}),
                },
            );
        }
        for name in ["A", "B"] {
            config.ports.insert(
                name.into(),
                Port {
                    physical: name.into(),
                    boards: Default::default(),
                    serial: None,
                    power: None,
                    routes: BTreeMap::from([
                        ("T113".into(), name.into()),
                        ("V861".into(), name.into()),
                    ]),
                    factory_routes: BTreeMap::new(),
                    observed_routes: BTreeMap::new(),
                    selected: "T113".into(),
                    enabled: true,
                    agent_flash: true,
                    agent_bind: false,
                    agent_serial: false,
                },
            );
        }
        state.save(config).unwrap();
        drop(state);
        station
    }
    #[test]
    fn shared_profiles_use_separate_consent_and_lock_only_the_selected_device() {
        let path = "PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(9)#USB(1)";
        assert_eq!(usb_resource(&format!("0:{path}")), usb_resource(&format!("location:{path}")));
        let dir = tempfile::tempdir().unwrap();
        let station = setup(&dir.path().join("db"), &dir.path().join("shared.img"));
        let mut s = station.0.lock().unwrap();
        let target = |path| {
            serde_json::from_value::<devices::LiveTarget>(json!({
                "key":path,"physical":path,"vid":1,"pid":2,"mode":"loader","chip":"T113"
            }))
            .unwrap()
        };
        let recipe = s.config.recipes["T113"].clone();
        assert!(claim_device(&mut s, recipe.clone(), target("A"), None, "agent").is_err());
        s.config.device_flash_grants.insert(recipe.name.clone());
        s.config.ports.get_mut("A").unwrap().enabled = false;
        assert!(claim_device(&mut s, recipe.clone(), target("A"), None, "agent").is_err());
        let b = claim_device(&mut s, recipe.clone(), target("B"), None, "agent").unwrap();
        assert_eq!(b.binding, "B");
        assert!(claim_device(&mut s, recipe.clone(), target("B"), None, "manual").is_err());
        assert!(claim(&mut s, "B", None, "agent", None).is_err());
        let c = claim_device(&mut s, recipe, target("unregistered"), None, "agent").unwrap();
        assert_eq!(c.physical, "unregistered");
        assert!(!s.config.ports.contains_key("unregistered"));
    }

    #[test]
    fn port_with_multiple_profiles_keeps_each_selector_and_local_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("station.sqlite");
        let station = setup(&db, &dir.path().join("test.img"));
        let mut s = station.0.lock().unwrap();
        let mut second = s.config.recipes["T113"].clone();
        second.name = "T113 Rescue".into();
        s.config.recipes.insert(second.name.clone(), second);
        let mut rk = s.config.recipes["V861"].clone();
        rk.name = "RK3576".into();
        rk.model = rk.name.clone();
        rk.kind = "openrockcli".into();
        s.config.recipes.insert(rk.name.clone(), rk);
        let setup = || PortSetup {
            name: "A".into(), recipe: "T113".into(), binding: "A".into(), enabled: false,
            agent_flash: false, agent_bind: false, agent_serial: None, create_only: false,
            additional_recipes: BTreeSet::from(["T113 Rescue".into(), "RK3576".into()]),
        };
        assert!(save_port(&mut s, setup(), "A".into()).is_err());
        assert!(!s.config.ports["A"].routes.contains_key("T113 Rescue"));
        s.config.ports.get_mut("A").unwrap().observed_routes.insert("RK3576".into(), "rk-selector".into());
        save_port(&mut s, setup(), "A".into()).unwrap();
        assert_eq!(s.config.ports["A"].selected, "T113");
        s.busy.insert("A".into());
        assert!(select_port_recipe(&mut s, "A", "RK3576").is_err());
        s.busy.remove("A");
        select_port_recipe(&mut s, "A", "RK3576").unwrap();
        drop(s);
        drop(station);
        let station = Station::open(&db).unwrap();
        let s = station.0.lock().unwrap();
        let port = &s.config.ports["A"];
        assert_eq!(port.routes.len(), 4);
        assert_eq!(port.routes[&port.selected], "rk-selector");
        assert_eq!(port.routes["T113 Rescue"], "A");
        assert!(!port.enabled && !port.agent_flash && !port.agent_bind);
    }

    #[test]
    fn manual_review_matches_recipe_and_physical_binding_at_claim_time() {
        let dir = tempfile::tempdir().unwrap();
        let station = setup(&dir.path().join("db"), &dir.path().join("current.img"));
        let mut s = station.0.lock().unwrap();
        let reviewed = ReviewedTarget {
            recipe: s.config.recipes["T113"].clone(),
            binding: "A".into(),
        };
        assert!(reviewed.validate(&s, "A").is_ok());
        assert!(reviewed.validate(&s, "B").is_err());
        s.config.ports.get_mut("A").unwrap().selected = "V861".into();
        assert!(reviewed.validate(&s, "A").is_err());
        s.config.ports.get_mut("A").unwrap().selected = "T113".into();
        s.config.recipes.get_mut("T113").unwrap().medium = "SPI NAND".into();
        assert!(reviewed.validate(&s, "A").is_err());
    }

    #[test]
    fn successful_selected_image_becomes_the_default_for_later_port_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("first.img");
        let station = setup(&dir.path().join("db"), &original);
        let mut s = station.0.lock().unwrap();
        let latest = dir.path().join("next.img").to_string_lossy().into_owned();
        let job = claim(&mut s, "A", Some(latest.clone()), "manual", None).unwrap();
        assert_eq!(s.config.recipes["T113"].image, original.to_string_lossy());
        assert!(remember_success(&mut s.config, &job, &job.recipe.options));
        s.busy.remove("A");
        let next = claim(&mut s, "A", None, "agent", None).unwrap();
        assert_eq!(next.image, latest);
        s.busy.remove("A");
        let override_job = claim(&mut s, "A", Some(original.to_string_lossy().into_owned()), "agent", None).unwrap();
        assert!(!remember_success(&mut s.config, &override_job, &override_job.recipe.options));
        assert_eq!(s.config.recipes["T113"].image, latest);
    }

    #[test]
    fn rebind_and_override_are_scoped_to_the_correct_job() {
        let dir = tempfile::tempdir().unwrap();
        let default = dir.path().join("current.img");
        let station = setup(&dir.path().join("db"), &default);
        let mut s = station.0.lock().unwrap();
        assert!(select_grant(&mut s, "A", "V861", true).is_err());
        let image = dir
            .path()
            .join("nightly.img")
            .to_string_lossy()
            .into_owned();
        let a = claim(&mut s, "A", Some(image.clone()), "agent", None).unwrap();
        assert_eq!(a.recipe.model, "T113");
        assert_eq!(a.image, image);
        assert!(claim(&mut s, "A", None, "manual", None).is_err());
        assert!(claim(&mut s, "B", None, "manual", None).is_ok());
        s.config.ports.get_mut("A").unwrap().agent_bind = true;
        assert!(select_grant(&mut s, "A", "unknown", true).is_err());
        select_grant(&mut s, "A", "V861", true).unwrap();
        assert!(claim(&mut s, "A", None, "agent", None).is_err());
        assert_eq!(a.recipe.model, "T113");
        s.busy.remove("A");
        let next = claim(&mut s, "A", None, "agent", None).unwrap();
        assert_eq!(next.recipe.model, "V861");
        assert_eq!(next.image, default.to_string_lossy());
    }
    #[test]
    fn disabled_and_revoked_ports_reject_agent_before_writing_a_record() {
        let dir = tempfile::tempdir().unwrap();
        let station = setup(&dir.path().join("db"), &dir.path().join("current.img"));
        let mut s = station.0.lock().unwrap();
        s.config.ports.get_mut("A").unwrap().enabled = false;
        assert!(claim(&mut s, "A", None, "agent", None).is_err());
        let b = s.config.ports.get_mut("B").unwrap();
        b.agent_flash = false;
        b.agent_bind = true;
        assert!(claim(&mut s, "B", None, "agent", None).is_err());
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM jobs", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn factory_claim_uses_the_batch_slot_without_creating_or_authorizing_saved_ports() {
        let dir = tempfile::tempdir().unwrap();
        let station = setup(&dir.path().join("db"), &dir.path().join("current.img"));
        let mut state = station.0.lock().unwrap();
        let mut batch = batch::Batch::new("test".into(), "V861".into(), batch::DEFAULT_CAPACITY);
        let slot = batch.slots.get_mut("工位 01").unwrap();
        slot.binding = "different-protocol-key".into();
        slot.physical = "A".into();
        slot.status = "queued".into();
        state.batch = Some(batch);
        assert!(state.reserved("A"));
        assert!(claim(&mut state, "A", None, "agent", None).is_err());
        let pinned = state.config.recipes["V861"].clone();
        state.config.recipes.get_mut("V861").unwrap().image = "new-default.img".into();
        let job = claim(&mut state, "工位 01", None, "factory", Some(("test", &pinned))).unwrap();
        assert_eq!(job.image, pinned.image);
        assert_eq!(job.recipe.model, "V861");
        assert_eq!(job.physical, "A");
        assert_eq!(job.binding, "different-protocol-key");
        assert!(claim(&mut state, "工位 01", None, "factory", Some(("test", &pinned))).is_err());
        assert!(claim(&mut state, "工位 01", None, "agent", None).is_err());
        assert_eq!(state.config.ports["A"].selected, "T113");
        assert!(state.config.ports["A"].agent_flash);
        assert_eq!(state.config.ports.len(), 2);
    }
    #[test]
    fn agent_activity_keeps_active_ports_and_actual_progress_across_other_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let station = setup(&dir.path().join("db"), &dir.path().join("image.img"));
        let mut s = station.0.lock().unwrap();
        let agent = claim(&mut s, "A", None, "agent", None).unwrap();
        let _manual = claim(&mut s, "B", None, "manual", None).unwrap();
        s.db.execute("INSERT INTO progress VALUES(?,38.5,'writing')", [&agent.id])
            .unwrap();
        for n in 0..111 {
            s.db.execute("INSERT INTO jobs(id,port,product,actor,image,started,finished,status) VALUES(?, 'C','T113','agent','image',1,2,'failed')",
                [format!("past-{n}")]).unwrap();
        }
        let view = activity_snapshot(&s).unwrap();
        let rows = view["jobs"].as_array().unwrap();
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[0]["id"], agent.id);
        assert_eq!(rows[0]["progress"], 38.5);
        assert_eq!(rows[0]["phase"], "writing");
        assert!(rows.iter().all(|j| j["actor"] == "agent"));
        assert_eq!(view["authorizedPorts"], 2);
        assert!(view.get("token").is_none());
    }

    #[test]
    fn configuration_survives_restart_and_abandoned_jobs_are_interrupted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let station = setup(&path, &dir.path().join("current.img"));
        let job = claim(&mut station.0.lock().unwrap(), "A", None, "manual", None).unwrap();
        drop(station);
        let reopened = Station::open(&path).unwrap();
        let s = reopened.0.lock().unwrap();
        assert!(s.config.recipes.contains_key("V861"));
        assert!(s.busy.is_empty());
        assert!(s.batch.is_none());
        assert_eq!(
            s.db.query_row("SELECT status FROM jobs WHERE id=?", [job.id], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "interrupted"
        );
    }
}
