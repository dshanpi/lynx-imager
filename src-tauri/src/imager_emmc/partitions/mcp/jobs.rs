use super::*;
use std::sync::MutexGuard;

// A single exclusive Loader claim can be parked between calls or owned by a worker.
// Never hold this mutex across USB, disk, station lock or operator interaction.
#[derive(Default)]
struct State {
    idle: Option<Idle>,
    active: Option<Task>,
    finished: Option<Value>,
}
static STATE: Mutex<State> = Mutex::new(State {
    idle: None,
    active: None,
    finished: None,
});
fn state() -> Result<MutexGuard<'static, State>> {
    STATE.lock().map_err(|_| anyhow!("分区任务状态不可用"))
}

struct Task {
    view: Value,
    approved: bool,
    cancelled: bool,
}
// Only the foreground desktop decision path can supply this proof. It is
// never deserialized, copied out over the pipe or constructed from MCP data.
#[cfg(all(windows, feature = "a1-early-consent"))]
pub(super) struct LocalConsent {
    job_id: String,
    scope_sha256: String,
}
#[cfg(all(windows, feature = "a1-early-consent"))]
impl LocalConsent {
    pub(super) fn job_id(&self) -> &str {
        &self.job_id
    }
    pub(super) fn scope_sha256(&self) -> &str {
        &self.scope_sha256
    }
}

impl Task {
    #[cfg(all(windows, feature = "a1-early-consent"))]
    fn commit_consent(&mut self) -> Result<LocalConsent> {
        let v = &self.view;
        ensure!(
            self.approved
                && !self.cancelled
                && v["status"] == "RUNNING"
                && v["transport"] == "linux-ram"
                && v["operation"] == "preauthorize"
                && v["remember_requested"] == true
                && v["authorization"]["can_remember"] == true
                && v["committing"] != true,
            "缺少本机提前授权"
        );
        let proof = LocalConsent {
            job_id: v["job_id"].as_str().context("缺少任务编号")?.into(),
            scope_sha256: v["authorization"]["scope_sha256"]
                .as_str()
                .context("缺少授权摘要")?
                .into(),
        };
        self.view["committing"] = json!(true);
        Ok(proof)
    }

    fn decline(&mut self) {
        self.cancelled = true;
        self.view["approval_outcome"] = json!("declined");
        self.view["status"] = json!("CANCELLING");
    }

    fn approval_ready(&mut self, elapsed: Duration, timestamp: u64) -> Result<bool> {
        ensure!(!self.cancelled, "分区操作已取消");
        if self.approved {
            return Ok(true);
        }
        if elapsed >= TTL
            || self.view["expires_at"]
                .as_u64()
                .is_some_and(|end| timestamp >= end)
        {
            self.view["approval_outcome"] = json!("timeout");
            // Publish the terminal state and error code together in finish().
            self.view["status"] = json!("CANCELLING");
            bail!("本机确认已超时，未执行写入");
        }
        Ok(false)
    }

    #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
    fn remember_locally(
        &mut self,
        id: &str,
        digest: &str,
        confirmation: &str,
        ack: bool,
    ) -> Result<()> {
        ensure!(
            self.view["transport"] == "linux-ram"
                && (self.view["operation"] == "write"
                    || (cfg!(feature = "a1-early-consent")
                        && self.view["operation"] == "preauthorize"))
                && self.view["authorization"]["can_remember"] == true,
            "此任务不可记住授权"
        );
        self.approve(id, digest, confirmation, ack)?;
        self.view["remember_requested"] = json!(true);
        Ok(())
    }

    fn approve(
        &mut self,
        id: &str,
        digest: &str,
        confirmation: &str,
        acknowledged: bool,
    ) -> Result<()> {
        let v = &self.view;
        ensure!(
            v["job_id"] == id
                && !self.cancelled
                && !self.approved
                && v["status"] == "AWAITING_CONFIRMATION",
            "确认请求已失效"
        );
        let required = if v["transport"] == "linux-ram" {
            ensure!(
                v["expires_at"].as_u64().is_some_and(|t| now() < t),
                "批准已过期"
            );
            v["confirmation_text"]
                .as_str()
                .context("缺少本机核对码")?
                .to_owned()
        } else {
            format!("A1 {}", v["key"].as_str().context("缺少端口")?)
        };
        ensure!(
            acknowledged && v["confirmation_sha256"] == digest && confirmation == required,
            "请核对设备和计划，输入指定的 A1 端口"
        );
        self.approved = true;
        self.view["approved_at"] = json!(now());
        self.view["status"] = json!("RUNNING");
        self.view["stage"] = json!(if self.view["operation"] == "preauthorize" {
            "正在复核配对与授权范围"
        } else {
            "正在复核目标和备份"
        });
        Ok(())
    }
}

#[cfg(all(windows, feature = "a1-ui-test"))]
pub(crate) fn decline_pending() {
    if let Ok(mut s) = state() {
        if let Some(t) = s
            .active
            .as_mut()
            .filter(|t| t.view["status"] == "AWAITING_CONFIRMATION" && !t.approved)
        {
            t.decline();
        }
    }
}

#[cfg(all(windows, feature = "a1-ram-maintenance"))]
struct LocalPrompt(tauri::WebviewWindow);
#[cfg(all(windows, feature = "a1-ram-maintenance"))]
impl Drop for LocalPrompt {
    fn drop(&mut self) {
        let _ = self.0.hide();
        let _ = self.0.set_skip_taskbar(true);
    }
}

pub(super) fn park(idle: Idle) -> Result<()> {
    let mut s = state()?;
    ensure!(
        s.idle.is_none() && s.active.is_none() && idle.valid(),
        "分区会话已失效或忙碌"
    );
    s.finished = None;
    park_locked(&mut s, idle);
    Ok(())
}

fn park_locked(s: &mut State, idle: Idle) {
    let id = idle.id.clone();
    let lifetime = idle.target.lifetime.clone();
    s.idle = Some(idle);
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = tokio::time::sleep(TTL) => {},
            _ = lifetime.cancelled() => {},
        }
        if let Ok(mut s) = state() {
            if s.idle.as_ref().is_some_and(|i| i.id == id && !i.valid()) {
                s.idle.take();
            }
        }
    });
}

pub(super) fn local_view() -> Result<Option<Value>> {
    let s = state()?;
    Ok(s.active
        .as_ref()
        .map(|task| task.view.clone())
        .or_else(|| {
            s.idle.as_ref().map(|idle| {
                json!({
                    "job_id":idle.id,"target":idle.target.grant,"key":idle.target.session.key,"transport":idle.target.session.loader.name(),
                    "status":"IDLE","stage":match idle.phase {
                        Phase::Inspected=>"已读取分区，等待下一步",
                        Phase::Previewed{..}=>"已生成预览，等待备份",
                        Phase::BackedUp{..}=>"已完成备份，等待写入请求"
                    }
                })
            })
        })
        .or_else(|| s.finished.clone()))
}
pub(super) fn approve(
    id: &str,
    digest: &str,
    confirmation: &str,
    acknowledged: bool,
) -> Result<()> {
    let mut s = state()?;
    let task = s.active.as_mut().context("没有待确认的任务")?;
    ensure!(
        task.view["operation"] != "preauthorize",
        "请明确选择记住本板授权"
    );
    task.approve(id, digest, confirmation, acknowledged)
}
#[cfg(all(windows, feature = "a1-remembered-upgrades"))]
pub(crate) fn approve_remember(id: &str, digest: &str, confirmation: &str, ack: bool) -> Reply<()> {
    state()
        .map_err(error)?
        .active
        .as_mut()
        .ok_or("没有待确认的任务")?
        .remember_locally(id, digest, confirmation, ack)
        .map_err(error)
}
pub(crate) fn cancel(id: &str) -> Reply<String> {
    cancel_request(id, false)
}
pub(super) fn cancel_local(id: &str) -> Reply<String> {
    cancel_request(id, true)
}
fn cancel_request(id: &str, local: bool) -> Reply<String> {
    let mut s = state().map_err(error)?;
    if s.idle.as_ref().is_some_and(|i| i.id == id) {
        s.idle.take();
        s.finished.take();
    } else if let Some(t) = s.active.as_mut().filter(|t| t.view["job_id"] == id) {
        if t.view["committing"] == true || t.view["approval_outcome"] == "timeout" {
            return Err("已结束确认，请查询任务结果".into());
        }
        if local && t.view["status"] == "AWAITING_CONFIRMATION" {
            t.decline();
            return Ok(json!({"cancel_requested":true}).to_string());
        }
        t.cancelled = true;
        t.view["status"] = json!("CANCELLING");
        t.view["stage"] = json!("正在停止");
    } else if s.finished.as_ref().is_some_and(|v| v["job_id"] == id) {
        s.finished.take();
    } else {
        return Err("未找到当前分区任务或会话".into());
    }
    Ok(json!({"cancel_requested":true}).to_string())
}

fn save(dir: &Path, view: &Value) -> Result<()> {
    let path = dir.join("jobs");
    engine::directory(&path)?;
    let id = view["job_id"].as_str().context("缺少任务编号")?;
    engine::persist(&path, &format!("{id}.json"), view)
}
fn read(dir: &Path, id: &str) -> Result<Value> {
    ensure!(
        id.strip_prefix("a1-")
            .is_some_and(|x| x.len() == 32 && x.bytes().all(|b| b.is_ascii_hexdigit())),
        "无效分区任务编号"
    );
    let mut view: Value = serde_json::from_slice(&engine::small_file(
        &dir.join("jobs").join(format!("{id}.json")),
    )?)?;
    ensure!(view["job_id"] == id, "分区任务编号不匹配");
    if matches!(
        view["status"].as_str(),
        Some("RUNNING" | "AWAITING_CONFIRMATION")
    ) {
        view["status"] = json!("INTERRUPTED");
        view["next_step"] = json!("lynx_inspect");
        view["error"] = json!("进程已中断，请重新读取分区并核对备份记录");
        if let Some(backup) = view["backup_id"].as_str() {
            if let Ok(record) = engine::open_record(dir, backup) {
                let r = json!(record);
                if r["journal"]["status"] == "NEEDS_RECOVERY" {
                    view["status"] = json!("NEEDS_RECOVERY");
                    view["journal"] = r["journal"].clone();
                }
            }
        }
    }
    Ok(view)
}

fn verification(view: &Value, scope: &str) -> Result<Value> {
    ensure!(
        matches!(view["operation"].as_str(), Some("write" | "restore")),
        "只能查询分区写入或恢复的读回结果"
    );
    ensure!(
        matches!(
            scope,
            "all" | "written" | "protected" | "p1" | "p2" | "p3" | "boot" | "gap"
        ),
        "不支持的校验范围"
    );
    let mut checks = vec![];
    for (group, kind) in [("write", "written"), ("protect", "protected")] {
        if let Some(ranges) = view["ranges"][group].as_array() {
            for range in ranges {
                let name = range["name"].as_str().context("校验范围缺少名称")?;
                if scope != "all" && scope != kind && scope != name {
                    continue;
                }
                let expected = &view["expected"][name];
                let actual = &view["journal"]["verified"][name];
                let sectors = range["end"]
                    .as_u64()
                    .context("范围无效")?
                    .checked_sub(range["start"].as_u64().context("范围无效")?)
                    .context("范围无效")?;
                checks.push(json!({"partition":name,"role":kind,"expected_sha256":expected,"actual_sha256":actual,
                    "read_sectors":if actual.is_string(){sectors}else{0},"matched":actual.is_string() && actual==expected}));
            }
        }
    }
    let mut result = json!({"job_id":view["job_id"],"status":view["status"],"scope":scope,"checks":checks,
        "verified":view["status"]=="SUCCEEDED" && !checks.is_empty() && checks.iter().all(|c|c["matched"]==true),
        "elapsed_ms":view["elapsed_ms"],"error":view["error"],"backup_id":view["backup_id"]});
    if let Some(auth) = view.get("authorization") {
        result["authorization"] = auth.clone();
    }
    Ok(result)
}

pub(crate) fn query(
    app: &AppHandle,
    id: &str,
    scope: Option<&str>,
    cursor: Option<u64>,
) -> Reply<String> {
    (|| -> Result<_> {
        let current = {
            let s = state()?;
            s.active
                .as_ref()
                .map(|t| &t.view)
                .into_iter()
                .chain(s.finished.as_ref())
                .find(|v| v["job_id"] == id)
                .cloned()
        };
        let mut view = match current {
            Some(v) => v,
            None => read(&root(app)?, id)?,
        };
        if let Some(scope) = scope {
            return Ok(verification(&view, scope)?.to_string());
        }
        if let (Some(cursor), Some(log)) = (cursor, view["log"].as_array_mut()) {
            log.retain(|e| e["cursor"].as_u64().unwrap_or(0) > cursor);
        }
        Ok(view.to_string())
    })()
    .map_err(error)
}

pub(super) struct Job {
    id: String,
    lifetime: CancellationToken,
    started: Instant,
    stage_started: Instant,
    previous: String,
    last: Instant,
}
impl Job {
    fn update<T>(&self, f: impl FnOnce(&mut Task) -> T) -> Result<T> {
        let mut s = state()?;
        let task = s
            .active
            .as_mut()
            .filter(|t| t.view["job_id"] == self.id)
            .context("任务已过期")?;
        Ok(f(task))
    }
    pub(super) fn check(&self) -> Result<()> {
        ensure!(
            !self.lifetime.is_cancelled() && !self.update(|t| t.cancelled)?,
            "分区操作已取消"
        );
        Ok(())
    }
    pub(super) fn progress(&mut self, stage: &str, done: u64, total: u64) -> Result<()> {
        self.check()?;
        let changed = self.previous != stage;
        if changed || done == total || self.last.elapsed() >= Duration::from_millis(250) {
            if changed {
                self.previous = stage.to_owned();
                self.stage_started = Instant::now();
            }
            self.last = Instant::now();
            self.update(|t| {
                let v = &mut t.view;
                if changed {
                    let cursor = v["cursor"].as_u64().unwrap_or_default() + 1;
                    v["cursor"] = json!(cursor);
                    v["log"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"cursor":cursor,"at":now(),"stage":stage}));
                }
                v["stage"] = json!(stage);
                v["done_bytes"] = json!(done);
                v["total_bytes"] = json!(total);
                v["elapsed_ms"] = json!(self.started.elapsed().as_millis() as u64);
                v["bytes_per_second"] = json!(
                    (done as f64 / self.stage_started.elapsed().as_secs_f64().max(0.1)) as u64
                );
            })?;
        }
        Ok(())
    }

    pub(super) fn confirm(
        &self,
        _app: &AppHandle,
        target: &Target,
        plan: &Plan,
        sha: &str,
        dir: &Path,
        #[cfg(all(windows, feature = "a1-remembered-upgrades"))] review: &mut authorization::Review,
    ) -> Result<()> {
        let plan_json = serde_json::to_value(plan)?;
        let ranges = plan.ranges()?;
        let fingerprint = digest(
            &json!({"job":self.id,"target":target.grant,"plan":sha,"execution":plan.digest()?}),
        )?;
        let start = Instant::now();
        #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
        let status = review.status()?;
        let snapshot = self.update(|t| {
            let v = &mut t.view;
            v["status"] = json!("AWAITING_CONFIRMATION");
            v["stage"] = json!("请在 LYNX Imager 的 MCP 接口页确认");
            v["awaiting_since"] = json!(now());
            v["expires_at"] = json!(now() + TTL.as_secs());
            v["ranges"] = ranges;
            v["expected"] = plan_json["expected"].clone();
            v["backup_id"] = json!(plan.record.id());
            v["backup_path"] = plan_json["record"]["path"].clone();
            v["image"] = json!(plan.image_path());
            v["source_sha256"] = plan_json["source_sha256"].clone();
            v["identity"] = json!(target.session.identity);
            v["plan_sha256"] = json!(sha);
            v["confirmation_sha256"] = json!(fingerprint);
            #[cfg(all(windows, feature = "a1-ram-maintenance"))]
            if let Source::Linux(device) = &target.session.loader {
                v["pairing"] = device.summary();
                #[cfg(feature = "a1-remembered-upgrades")]
                {
                    v["authorization"] = status;
                    if review.remembered() {
                        // Publish atomically: never expose a spurious confirmation
                        // or an operator code to a polling client.
                        t.approved = true;
                        v["status"] = json!("RUNNING");
                        v["stage"] = json!("已匹配本机授权，正在复核设备和备份");
                        v["approved_at"] = json!(now());
                        v["approval_wait_ms"] = json!(0);
                        v.as_object_mut().unwrap().remove("awaiting_since");
                        v.as_object_mut().unwrap().remove("expires_at");
                        return v.clone();
                    }
                }
                v["confirmation_text"] = json!(format!(
                    "A1 {} {}",
                    linux_ro::SERIAL_PORT,
                    &fingerprint[..6]
                ));
                v["stage"] = json!("请在本机 LYNX 窗口核对并确认");
            }
            v.clone()
        })?;
        #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
        if review.remembered() {
            self.check()?;
            review.recheck()?;
            return self.save_review(dir, review, &snapshot);
        }
        let approved = self.wait_local(_app, dir, start, &snapshot)?;
        #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
        self.save_review(dir, review, &approved)?;
        #[cfg(not(all(windows, feature = "a1-remembered-upgrades")))]
        save(dir, &approved)?;
        Ok(())
    }

    fn wait_local(
        &self,
        _app: &AppHandle,
        dir: &Path,
        start: Instant,
        snapshot: &Value,
    ) -> Result<Value> {
        save(dir, snapshot)?;
        #[cfg(all(windows, feature = "a1-ram-maintenance"))]
        let _visible = if snapshot["transport"] == "linux-ram" {
            let prompt = LocalPrompt(
                _app.get_webview_window("main")
                    .context("无法打开本机确认窗口")?,
            );
            prompt.0.set_skip_taskbar(false)?;
            prompt.0.unminimize()?;
            prompt.0.show()?;
            prompt.0.set_focus()?;
            Some(prompt)
        } else {
            None
        };
        loop {
            self.check()?;
            if self.update(|t| t.approval_ready(start.elapsed(), now()))?? {
                return self.update(|t| {
                    t.view["approval_wait_ms"] = json!(start.elapsed().as_millis() as u64);
                    t.view.clone()
                });
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    #[cfg(all(windows, feature = "a1-early-consent"))]
    pub(super) fn preauthorize(
        &self,
        app: &AppHandle,
        target: &mut Target,
        dir: &Path,
        session: &str,
    ) -> Result<Value> {
        let mut review = checked_pairing(app, target, dir)?;
        let status = review.status()?;
        let enroll = !review.remembered();
        if enroll {
            ensure!(
                status["can_remember"] == true,
                "授权记录无效，请在本机撤销后重试"
            );
            let Source::Linux(device) = &target.session.loader else {
                bail!("需要 RAM 配对")
            };
            let pairing = device.summary();
            let fingerprint = digest(&json!({"operation":"preauthorize","job":self.id,
                "session":session,"scope":status["scope_sha256"],"boot_id":pairing["boot_id"]}))?;
            let start = Instant::now();
            let snapshot = self.update(|t| {
                let v = &mut t.view;
                v["status"] = json!("AWAITING_CONFIRMATION");
                v["stage"] = json!("请在本机确认记住本板升级授权");
                v["awaiting_since"] = json!(now());
                v["expires_at"] = json!(now() + TTL.as_secs());
                v["authorization"] = status.clone();
                v["pairing"] = pairing;
                v["identity"] = json!(target.session.identity);
                v["ranges"] = Selection::Both.ranges(linux_ro::SECTORS);
                v["confirmation_sha256"] = json!(fingerprint);
                v["confirmation_text"] = json!(format!(
                    "A1 {} {}",
                    linux_ro::SERIAL_PORT,
                    &fingerprint[..6]
                ));
                v.clone()
            })?;
            let approved = self.wait_local(app, dir, start, &snapshot)?;
            save(dir, &approved)?;
            // Re-read the live MBR and partition headers after the human delay.
            review = checked_pairing(app, target, dir)?;
            ensure!(review.status()? == status, "提前授权范围已变化，请重新配对");
            self.check()?;
            let proof = self.update(Task::commit_consent)??;
            review.enroll(&proof)?;
        }
        self.check()?;
        let audit = review.early_audit(enroll)?;
        target.preapproved = Some(audit["grant_id"].as_str().context("缺少授权编号")?.into());
        self.update(|t| {
            t.view["authorization"] = audit;
            t.view["approval_outcome"] = json!(if enroll { "approved" } else { "matched" });
            if !enroll {
                t.view["approval_wait_ms"] = json!(0);
            }
        })?;
        Ok(
            json!({"transport":"linux-ram","session_id":session,"read_only":target.session.loader.read_only(),
            "expires_in_seconds":TTL.as_secs(),"touched":[],"wrote_device":false}),
        )
    }

    #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
    fn save_review(
        &self,
        dir: &Path,
        review: &mut authorization::Review,
        view: &Value,
    ) -> Result<()> {
        let audit = review.decision(view["remember_requested"] == true, view)?;
        let approved = self.update(|t| {
            t.view["authorization"] = audit;
            t.view.clone()
        })?;
        save(dir, &approved)
    }

    #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
    pub(super) fn complete_review(&self, review: &authorization::Review, record: &Value) {
        if let Ok(mut audit) = self.update(|t| t.view["authorization"].clone()) {
            review.complete(record, &mut audit, self.check().is_ok());
            let _ = self.update(|t| t.view["authorization"] = audit);
        }
    }
}

#[cfg(all(windows, feature = "a1-early-consent"))]
fn checked_pairing(
    app: &AppHandle,
    target: &mut Target,
    dir: &Path,
) -> Result<authorization::Review> {
    target.check(app)?;
    let session = &mut target.session;
    let table = engine::check_update(&mut session.loader, dir, &session.identity)?;
    ensure!(
        table.a1_layout && table.compatible && table.sectors == linux_ro::SECTORS,
        "需要已验证的 A1 eMMC 布局"
    );
    target.check(app)?;
    authorization::Review::paired(dir, target)
}

#[cfg(all(windows, feature = "a1-early-consent"))]
pub(crate) fn request_preauthorization(app: AppHandle, session: String) -> Result<Value> {
    let lifetime = state()?
        .idle
        .as_ref()
        .filter(|i| i.id == session)
        .context("请先读取当前 A1 RAM 配对")?
        .target
        .lifetime
        .clone();
    Ok(serde_json::from_str(&start(
        app,
        lifetime,
        Operation::Preauthorize(session),
    )?)?)
}

pub(crate) fn submit(app: AppHandle, lifetime: CancellationToken, op: Operation) -> Reply<String> {
    start(app, lifetime, op).map_err(error)
}

fn start(app: AppHandle, lifetime: CancellationToken, op: Operation) -> Result<String> {
    ensure!(!lifetime.is_cancelled(), "MCP 服务已停止");
    let id = format!("a1-{}", nonce());
    let dir = root(&app)?;
    let (idle, initial) = {
        let mut s = state()?;
        ensure!(s.active.is_none(), "已有分区任务运行中");
        let idle = s.idle.as_ref().context("需要先调用 lynx_inspect")?;
        let operation = op.validate(idle)?;
        let view = json!({"job_id":id,"operation":operation,"status":"RUNNING","stage":"复核设备",
            "transport":idle.target.session.loader.name(),"read_only":idle.target.session.loader.read_only(),
            "key":idle.target.session.key,"target":idle.target.grant,"started_at":now(),"log":[],"cursor":0});
        #[cfg(all(windows, feature = "a1-ui-test"))]
        let view = if let Source::Linux(device) = &idle.target.session.loader {
            let mut view = view;
            view["pairing"] = device.summary();
            view
        } else {
            view
        };
        let idle = s.idle.take().unwrap();
        s.active = Some(Task {
            view: view.clone(),
            cancelled: false,
            approved: false,
        });
        (idle, view)
    };
    let mut job = Job {
        id: id.clone(),
        lifetime: idle.target.lifetime.clone(),
        started: Instant::now(),
        stage_started: Instant::now(),
        previous: String::new(),
        last: Instant::now(),
    };
    tauri::async_runtime::spawn_blocking(move || {
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            save(&dir, &initial)?;
            op.perform(&app, idle, &mut job, &dir)
        }))
        .unwrap_or_else(|_| Err(anyhow!("分区任务意外中止，请重新读取备份状态")));
        if let Err(e) = finish(&job, &dir, run) {
            log::error!("A1 MCP task {}: {e}", job.id);
        }
    });
    Ok(json!({"job_id":id,"status":"RUNNING","poll":"lynx_job"}).to_string())
}

fn finish(job: &Job, dir: &Path, run: Result<(Value, Option<Idle>)>) -> Result<()> {
    let (mut view, cancelled) = job.update(|t| (t.view.clone(), t.cancelled))?;
    view["finished_at"] = json!(now());
    view["elapsed_ms"] = json!(job.started.elapsed().as_millis() as u64);
    let next = match run {
        Ok((result, next)) => {
            view["status"] = json!("SUCCEEDED");
            view["stage"] = json!("已完成");
            if let Some(j) = result["record"].get("journal") {
                view["journal"] = j.clone();
            }
            view["result"] = result;
            if let Some(auth) = view.get("authorization").cloned() {
                view["result"]["authorization"] = auth;
            }
            next
        }
        Err(e) => {
            let reason = error(e);
            let mut recovery = reason.contains("NEEDS_RECOVERY");
            if let Some(b) = view["backup_id"]
                .as_str()
                .and_then(|id| engine::open_record(dir, id).ok())
            {
                let journal = json!(b)["journal"].clone();
                if journal["status"] == "NEEDS_RECOVERY" {
                    recovery = true;
                    view["journal"] = journal;
                }
            }
            view["status"] = json!(if recovery {
                "NEEDS_RECOVERY"
            } else if cancelled || job.lifetime.is_cancelled() {
                "CANCELLED"
            } else {
                "FAILED"
            });
            view["stage"] = json!(if recovery {
                "请保持维护环境并恢复原备份"
            } else {
                "任务已停止"
            });
            view["error_code"] = view["status"].clone();
            if !recovery {
                match view["approval_outcome"].as_str() {
                    Some("declined") => {
                        view["status"] = json!("DECLINED");
                        view["error_code"] = json!("APPROVAL_DECLINED");
                        view["stage"] = json!("本机用户已拒绝");
                    }
                    Some("timeout") => {
                        view["status"] = json!("TIMED_OUT");
                        view["error_code"] = json!("APPROVAL_TIMEOUT");
                        view["stage"] = json!("等待本机确认超时");
                    }
                    _ => {}
                }
            }
            view["next_step"] = json!(if recovery {
                "lynx_inspect_then_lynx_restore"
            } else {
                "lynx_inspect"
            });
            view["error"] = json!(reason);
            None
        }
    };
    if let Err(e) = save(dir, &view) {
        view["persistence_error"] = json!(format!("任务结果保存失败：{e}"));
        log::error!("A1 MCP task {}: cannot save final status: {e}", job.id);
    }
    let mut s = state()?;
    let task = s.active.take().context("分区任务已释放")?;
    // Publish the result and its next token atomically so immediate polling cannot race parking.
    if let Some(idle) = next.filter(|i| i.valid() && !task.cancelled) {
        park_locked(&mut s, idle);
    }
    s.finished = Some(view);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_is_local_target_bound_and_single_use() {
        let mut req = Task {
            view: json!({"job_id":"one","key":"1:9.2","confirmation_sha256":"abc",
            "status":"AWAITING_CONFIRMATION"}),
            cancelled: false,
            approved: false,
        };
        assert!(req.approve("other", "abc", "A1 1:9.2", true).is_err());
        assert!(req.approve("one", "bad", "A1 1:9.2", true).is_err());
        assert!(req.approve("one", "abc", "A1 1:9.3", true).is_err());
        assert!(req.approve("one", "abc", "A1 1:9.2", false).is_err());
        req.cancelled = true;
        assert!(req.approve("one", "abc", "A1 1:9.2", true).is_err());
        req.cancelled = false;
        assert!(req.approve("one", "abc", "A1 1:9.2", true).is_ok());
        assert!(req.approve("one", "abc", "A1 1:9.2", true).is_err());
    }

    #[test]
    fn ram_local_confirmation_expires_and_is_not_replayable() {
        let mut t = Task {
            view: json!({"job_id":"test","transport":"linux-ram","confirmation_sha256":"abc",
                "confirmation_text":"A1 COM114 abcdef","expires_at":now()-1,
                "status":"AWAITING_CONFIRMATION"}),
            approved: false,
            cancelled: false,
        };
        assert!(t.approve("test", "abc", "A1 COM114 abcdef", true).is_err());
        t.view["expires_at"] = json!(now() + 60);
        assert!(t.approve("test", "abc", "A1 COM114", true).is_err());
        assert!(t.approve("test", "abc", "A1 COM114 abcdef", false).is_err());
        assert!(t.approve("test", "abc", "A1 COM114 abcdef", true).is_ok());
        assert!(t.approve("test", "abc", "A1 COM114 abcdef", true).is_err());
    }

    #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
    #[test]
    fn remember_requires_valid_local_write_confirmation() {
        let mut task = Task {
            view: json!({"job_id":"test","transport":"linux-ram","confirmation_sha256":"abc",
                "confirmation_text":"A1 COM114 abcdef","expires_at":now()+60,"operation":"restore",
                "authorization":{"can_remember":true},"status":"AWAITING_CONFIRMATION"}),
            approved: false,
            cancelled: false,
        };
        let decide = |t: &mut Task| t.remember_locally("test", "abc", "A1 COM114 abcdef", true);
        assert!(decide(&mut task).is_err());
        task.view["operation"] = json!("write");
        task.view["authorization"]["can_remember"] = json!(false);
        assert!(decide(&mut task).is_err());
        task.view["authorization"]["can_remember"] = json!(true);
        assert!(task
            .remember_locally("test", "abc", "A1 COM114 abcdef", false)
            .is_err());
        assert!(task
            .remember_locally("test", "abc", "A1 COM114 000000", true)
            .is_err());
        assert!(!task.approved && task.view.get("remember_requested").is_none());
        assert!(decide(&mut task).is_ok());
        assert!(task.approved && task.view["remember_requested"] == true);
        assert!(decide(&mut task).is_err());
    }

    #[test]
    fn timeout_rejection_and_cancellation_are_distinct() {
        let pending = || Task {
            view: json!({"status":"AWAITING_CONFIRMATION","expires_at":100}),
            cancelled: false,
            approved: false,
        };
        let mut task = pending();
        assert!(!task.approval_ready(Duration::ZERO, 99).unwrap());
        assert!(task.approval_ready(Duration::ZERO, 100).is_err());
        assert_eq!(task.view["approval_outcome"], "timeout");
        let mut task = pending();
        assert!(task.approval_ready(TTL, 99).is_err());
        assert_eq!(task.view["approval_outcome"], "timeout");
        let mut task = pending();
        task.decline();
        assert!(task.approval_ready(TTL, 100).is_err());
        assert_eq!(task.view["approval_outcome"], "declined");
        let mut task = pending();
        task.cancelled = true;
        assert!(task.approval_ready(TTL, 100).is_err());
        assert!(task.view.get("approval_outcome").is_none());
    }

    #[cfg(all(windows, feature = "a1-early-consent"))]
    #[test]
    fn r6_synthetic_scope_receipt_is_single_use_and_shared_with_r5() -> Result<()> {
        // Offline state only. No UI, callbacks, IPC, station or real authorization path.
        let tmp = tempfile::tempdir()?;
        let home = tmp.path();
        let mut review = authorization::Review::simulated(home, true)?;
        let status = review.status()?;
        let mut t = Task {
            view: json!({"job_id":"a1-offline","transport":"linux-ram","operation":"preauthorize",
                "status":"RUNNING","authorization":status}),
            approved: false,
            cancelled: false,
        };
        assert!(review.early_audit(false).is_err());
        assert!(t.commit_consent().is_err());
        t.approved = true;
        assert!(t.commit_consent().is_err());
        t.view["remember_requested"] = json!(true);
        t.cancelled = true;
        assert!(t.commit_consent().is_err());
        t.cancelled = false;
        t.view["operation"] = json!("restore");
        assert!(t.commit_consent().is_err());
        t.view["operation"] = json!("preauthorize");
        let mut proof = t.commit_consent()?;
        assert!(t.commit_consent().is_err());
        let expected = std::mem::take(&mut proof.scope_sha256);
        assert!(review.enroll(&proof).is_err());
        assert_eq!(home.read_dir()?.count(), 0);
        proof.scope_sha256 = expected;
        review.enroll(&proof)?;
        assert!(review.enroll(&proof).is_err());
        let first = review.early_audit(true)?;
        let id = first["grant_id"].as_str().unwrap();
        assert_eq!(first["mode"], "local_preauthorization");
        assert_eq!(first["saved"], true);
        assert_eq!(first["original_job"], "a1-offline");
        let mut reopened = authorization::Review::simulated(home, true)?;
        reopened.require_grant(id)?;
        assert!(reopened.require_grant("another").is_err());
        assert!(authorization::Review::simulated(home, false)?
            .require_grant(id)
            .is_err());
        let again = reopened.early_audit(false)?;
        assert_eq!(again["grant_id"], id);
        assert_eq!(again["mode"], "remembered");
        assert_eq!(again["saved"], false);
        let update = reopened.decision(
            false,
            &json!({"job_id":"a1-next","source_sha256":"d".repeat(64)}),
        )?;
        assert_eq!(update["grant_id"], id);
        assert_eq!(update["mode"], "remembered");
        tmp.close()?;
        assert!(reopened.require_grant(id).is_err());
        Ok(())
    }

    #[test]
    fn durable_jobs_and_scoped_results() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let id = format!("a1-{}", nonce());
        let mut v = json!({"job_id":id,"operation":"write","status":"AWAITING_CONFIRMATION",
            "ranges":Selection::Both.ranges(122142720)});
        save(dir.path(), &v)?;
        assert_eq!(read(dir.path(), &id)?["status"], "INTERRUPTED");
        assert!(read(dir.path(), "a1-../state").is_err());
        assert_eq!(verification(&v, "all")?["verified"], false);
        v["status"] = json!("SUCCEEDED");
        v["expected"] = json!({"boot":"a","gap":"b","p1":"c","p2":"d","p3":"e"});
        v["journal"] = json!({"verified":v["expected"]});
        save(dir.path(), &v)?;
        let saved = read(dir.path(), &id)?;
        assert_eq!(verification(&saved, "all")?["verified"], true);
        assert_eq!(
            verification(&saved, "p3")?["checks"][0]["read_sectors"],
            117686272
        );
        assert_eq!(
            verification(&saved, "protected")?["checks"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            verification(&saved, "written")?["checks"][0]["partition"],
            "p2"
        );
        v["journal"]["verified"]["p2"] = json!("bad");
        assert_eq!(verification(&v, "all")?["verified"], false);
        assert!(verification(&v, "none").is_err());
        Ok(())
    }
}
