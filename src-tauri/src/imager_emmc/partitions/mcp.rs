//! Station MCP partition tools. The desktop operator is the only source of write approval.
//! This state is deliberately separate from the GUI token store and whole-disk jobs.
use super::*;
use crate::station::mcp::PartitionGrant;
use anyhow::{anyhow, bail};
use engine::Selection;
use rmcp::schemars;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{path::Path, time::SystemTime};
use tokio_util::sync::CancellationToken;

#[cfg(all(windows, feature = "a1-remembered-upgrades"))]
pub(crate) mod authorization;
mod jobs;
#[cfg(all(windows, feature = "a1-remembered-upgrades"))]
pub(crate) use jobs::approve_remember;
#[cfg(all(windows, feature = "a1-early-consent"))]
pub(crate) use jobs::request_preauthorization;
#[cfg(all(windows, feature = "a1-ui-test"))]
pub(crate) mod linux_ro;
#[cfg(all(windows, feature = "a1-ui-test"))]
pub(crate) use jobs::decline_pending;
use jobs::Job;
pub(crate) use jobs::{cancel, query, submit};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Inspect {
    port: String,
    product: String,
    storage: Option<String>,
    /// Explicitly paired sessions require "linux-ro" or R4 "linux-ram". Omit for RockUSB.
    #[cfg(all(windows, feature = "a1-ui-test"))]
    transport: Option<String>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreviewArgs {
    session_id: String,
    image: PathBuf,
    manifest: Option<PathBuf>,
    signature: Option<PathBuf>,
    mode: Option<String>,
    /// p2 then p1 (default), or just p1 or p2.
    partitions: Option<Vec<String>>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackupArgs {
    /// For an update, supply only plan_id. Otherwise use a fresh session_id.
    plan_id: Option<String>,
    session_id: Option<String>,
    /// Optional partition number for standalone export (with session_id only).
    partition: Option<usize>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriteArgs {
    plan_id: String,
    plan_sha256: String,
    backup_id: String,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Restore {
    session_id: String,
    backup_id: String,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Verify {
    pub job_id: String,
    /// all (default), written, protected, boot, gap, p1, p2 or p3.
    pub scope: Option<String>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cancel {
    /// Active job_id, idle session_id or idle plan_id.
    pub id: String,
}

impl PreviewArgs {
    fn validate(&self) -> Result<Selection> {
        ensure!(
            self.mode.as_deref().unwrap_or("preserve_data") == "preserve_data",
            "仅支持 preserve_data"
        );
        let path = &self.image;
        ensure!(
            path.is_absolute()
                && path.file_name().is_some()
                && !path.to_string_lossy().chars().any(char::is_control),
            "请提供本地镜像绝对路径"
        );
        #[cfg(windows)]
        {
            use std::path::{Component, Prefix};
            ensure!(
                matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
                    && !path.to_string_lossy()[2..].contains(':'),
                "不接受网络路径、设备路径或备用数据流"
            );
        }
        for (given, required) in [
            (&self.manifest, "a1-layout.json"),
            (&self.signature, "a1-layout.json.sig"),
        ] {
            ensure!(
                given
                    .as_ref()
                    .is_none_or(|v| v == &path.with_file_name(required)),
                "只支持镜像同目录的 {required}"
            );
        }
        match self.partitions.as_deref() {
            None => Ok(Selection::Both),
            Some([p]) if p == "p1" => Ok(Selection::P1),
            Some([p]) if p == "p2" => Ok(Selection::P2),
            Some([a, b]) if (a == "p2" && b == "p1") || (a == "p1" && b == "p2") => {
                Ok(Selection::Both)
            }
            _ => bail!("仅允许 p2、p1 或其中一个分区，不允许重复"),
        }
    }
}

fn nonce() -> String {
    format!("{:032x}", rand::random::<u128>())
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn digest(value: &Value) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(value)?)))
}

enum Source {
    Rock {
        endpoint: Endpoint,
        loader: Loader,
    },
    #[cfg(all(windows, feature = "a1-ui-test"))]
    Linux(linux_ro::Device),
}
impl Source {
    fn name(&self) -> &'static str {
        match self {
            Self::Rock { loader, .. } => loader.io.name(),
            #[cfg(all(windows, feature = "a1-ui-test"))]
            Self::Linux(device) => device.name(),
        }
    }
    fn read_only(&self) -> bool {
        match self {
            Self::Rock { loader, .. } => loader.read_only(),
            #[cfg(all(windows, feature = "a1-ui-test"))]
            Self::Linux(device) => device.read_only(),
        }
    }
    fn check(&self) -> Result<()> {
        match self {
            Self::Rock { endpoint, .. } => endpoint.check(),
            #[cfg(all(windows, feature = "a1-ui-test"))]
            Self::Linux(device) => device.check(),
        }
    }
}
impl Disk for Source {
    fn sectors(&mut self) -> Result<u64> {
        match self {
            Self::Rock { loader, .. } => Disk::sectors(loader),
            #[cfg(all(windows, feature = "a1-ui-test"))]
            Self::Linux(device) => device.sectors(),
        }
    }
    fn read(&mut self, lba: u64, b: &mut [u8]) -> Result<()> {
        match self {
            Self::Rock { loader, .. } => Disk::read(loader, lba, b),
            #[cfg(all(windows, feature = "a1-ui-test"))]
            Self::Linux(device) => device.read(lba, b),
        }
    }
    fn finish_read(&mut self) -> Result<()> {
        match self {
            Self::Rock { .. } => Ok(()),
            #[cfg(all(windows, feature = "a1-ui-test"))]
            Self::Linux(device) => device.check(),
        }
    }
    fn write(&mut self, _: WriteBlock<'_>) -> Result<()> {
        // The write executor below accepts only the original, checked USB loader.
        bail!(READ_ONLY_ERROR)
    }
}
struct McpSession {
    loader: Source,
    _guard: HardwareActivityGuard,
    key: String,
    identity: String,
}
struct Target {
    session: McpSession,
    grant: PartitionGrant,
    lifetime: CancellationToken,
    #[cfg(all(windows, feature = "a1-early-consent"))]
    preapproved: Option<String>,
}
impl Target {
    fn check(&self, app: &AppHandle) -> Result<()> {
        ensure!(!self.lifetime.is_cancelled(), "MCP 服务已停止");
        #[cfg(all(windows, feature = "a1-ui-test"))]
        if let Source::Linux(device) = &self.session.loader {
            return device.check();
        }
        crate::flash_owner::check_start("openrockcli").map_err(anyhow::Error::msg)?;
        self.session.loader.check()?;
        self.grant
            .check(app, &self.session.key)
            .map_err(anyhow::Error::msg)
    }
}

enum Phase {
    Inspected,
    Previewed {
        digest: String,
        staged: engine::Staged,
    },
    BackedUp {
        digest: String,
        plan: Plan,
    },
}

struct Idle {
    id: String,
    since: Instant,
    target: Target,
    phase: Phase,
}
impl Idle {
    fn new(id: String, target: Target, phase: Phase) -> Self {
        Self {
            id,
            since: Instant::now(),
            target,
            phase,
        }
    }
    fn valid(&self) -> bool {
        self.since.elapsed() < TTL && !self.target.lifetime.is_cancelled()
    }
}

fn open_source(
    app: &AppHandle,
    grant: &PartitionGrant,
    _req: &Inspect,
    _life: &CancellationToken,
) -> Result<(McpSession, Table)> {
    #[cfg(all(windows, feature = "a1-ui-test"))]
    if linux_ro::active(app) || _req.transport.is_some() {
        ensure!(
            linux_ro::active(app)
                && _req.transport.as_deref()
                    == Some(if linux_ro::is_ram(app) {
                        "linux-ram"
                    } else {
                        "linux-ro"
                    }),
            "LINUX_PAIRING · 需要对应的专用通道及显式 transport，禁止切换传输"
        );
        return linux_ro::open_device(app, grant, _life);
    }
    let endpoint =
        unique_key().with_context(|| format!("期望 {}，检测时间 {}", grant.physical, now()))?;
    grant
        .check(app, &endpoint.key)
        .map_err(anyhow::Error::msg)?;
    let (s, table) = open(app, endpoint)?;
    Ok((
        McpSession {
            loader: Source::Rock {
                endpoint: s.endpoint,
                loader: s.loader,
            },
            _guard: s._guard,
            key: s.key,
            identity: s.identity,
        },
        table,
    ))
}

pub(crate) async fn inspect(
    app: AppHandle,
    lifetime: CancellationToken,
    req: Inspect,
) -> Reply<String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        ensure!(req.storage.as_deref().unwrap_or("emmc-user") == "emmc-user","仅支持 emmc-user");
        ensure!(!lifetime.is_cancelled(),"MCP 服务已停止");
        let grant = PartitionGrant::get(&app, &req.port, &req.product).map_err(anyhow::Error::msg)?;
        let (session, table) = open_source(&app, &grant, &req, &lifetime)?;
        let key=session.key.clone();
        let read_only=session.loader.read_only();
        let transport=session.loader.name();
        let target = Target {session,grant,lifetime,
            #[cfg(all(windows, feature = "a1-early-consent"))]
            preapproved:None,
        };
        target.check(&app)?;
        let dir = root(&app)?;
        let identity = &target.session.identity;
        let records: Vec<_> = engine::records(&dir)?.into_iter().filter(|r| r.matches(&key,identity)).collect();
        let session_id = nonce();
        let mut view = json!({
            "session_id":session_id,"expires_in_seconds":TTL.as_secs(),"target":target.grant,
            "physical":target.grant.physical,"key":key,"chip":"RK3576","mode":"Loader","storage":"emmc-user",
            "identity":identity,"identity_kind":"layout_and_uuid_not_hardware_cid",
            "capacity_sectors":table.sectors,"logical_sector_bytes":512,"backup_directory":dir,
            "backups":records,"observed_at":now(),
            "transport":transport,"read_only":read_only,
            "capabilities":{"read_lba":true,"export":!table.a1_layout || table.compatible,
                "write":!read_only && table.compatible,"restore":!read_only,"preserve_data_candidate":table.compatible,
                "write_requires":"signed_a1_image_verified_backup_and_local_confirmation",
                "allowed_partitions":["p2","p1"],"erase":false,"reboot":false}
        });
        if read_only {
            view["capabilities"]["write_requires"]=Value::Null;
            view["capabilities"]["allowed_partitions"]=json!([]);
        }
        #[cfg(all(windows, feature = "a1-ui-test"))]
        if let Source::Linux(device) = &target.session.loader {
            view["mode"]=json!("Linux");
            view["pairing"]=device.summary();
            view["capabilities"]["read_lba"]=Value::Null;
            view["capabilities"]["linux_block_read"]=json!(true);
            view["capabilities"]["export_partitions"]=json!([1,2]);
            view["capabilities"]["p3"]=json!("hash_only");
            if transport=="linux-ram" {
                view["identity_kind"]=json!("paired_cid_saved_grant_mbr_capacity_and_p3_uuid");
                view["capabilities"]["recovery_only"]=json!(!table.compatible);
                view["capabilities"]["local_confirmation"]=json!(true);
                view["capabilities"]["update_order"]=json!(["p2","p1"]);
                #[cfg(feature = "a1-remembered-upgrades")]
                {
                    let eligible = table.compatible && !records.iter().any(|r|json!(r)["journal"]["status"]=="NEEDS_RECOVERY");
                    view["authorization"] = authorization::Review::new(&dir,&target,eligible)?.status()?;
                    #[cfg(feature = "a1-early-consent")]
                    if eligible {
                        // A read-only RAM session can enroll the exact pairing for a
                        // later boot, but its current write capabilities never change.
                        view["preauthorization"]=authorization::Review::paired(&dir,&target)?.status()?;
                    }
                    if view["authorization"]["matched"]==true {
                        view["capabilities"]["write_requires"]=json!("signed_a1_image_verified_backup_and_matching_local_grant");
                        view["capabilities"]["local_confirmation"]=json!(false);
                    }
                }
            }
        }
        if let Value::Object(fields) = serde_json::to_value(&table)? {
            view.as_object_mut().unwrap().extend(fields);
        }
        jobs::park(Idle::new(session_id,target,Phase::Inspected))?;
        Ok(view.to_string())
    }).await.map_err(|e|e.to_string())?.map_err(error)
}

pub(crate) enum Operation {
    #[cfg(all(windows, feature = "a1-early-consent"))]
    Preauthorize(String),
    Plan(PreviewArgs),
    Backup(BackupArgs),
    Write(WriteArgs),
    Restore(Restore),
}
impl Operation {
    fn validate(&self, idle: &Idle) -> Result<&'static str> {
        ensure!(idle.valid(), "会话已过期，请重新读取分区");
        #[cfg(all(windows, feature = "a1-early-consent"))]
        if let Self::Preauthorize(session) = self {
            ensure!(
                matches!(idle.phase, Phase::Inspected)
                    && session == &idle.id
                    && idle.target.session.loader.name() == "linux-ram",
                "请先读取当前 A1 RAM 配对"
            );
            return Ok("preauthorize");
        }
        ensure!(
            !idle.target.session.loader.read_only()
                || matches!(self, Self::Plan(_) | Self::Backup(_)),
            READ_ONLY_ERROR
        );
        match (self, &idle.phase) {
            (Self::Plan(req), Phase::Inspected) if req.session_id == idle.id => {
                let selection = req.validate()?;
                ensure!(
                    idle.target.session.loader.name() != "linux-ram"
                        || selection == Selection::Both,
                    "R4 只支持先 p2 后 p1 的完整保数据计划"
                );
                Ok("plan")
            }
            (Self::Backup(req), Phase::Inspected)
                if req.session_id.as_ref() == Some(&idle.id) && req.plan_id.is_none() =>
            {
                ensure!(req.partition != Some(0), "分区编号从 1 开始");
                ensure!(
                    !matches!(idle.target.session.loader.name(), "linux-ro" | "linux-ram")
                        || matches!(req.partition, None | Some(1 | 2)),
                    "LINUX_RO_HASH_ONLY · 仅允许导出 p1/p2，p3 仅在系统备份中计算 SHA-256"
                );
                Ok("backup")
            }
            (Self::Backup(req), Phase::Previewed { .. })
                if req.plan_id.as_ref() == Some(&idle.id)
                    && req.session_id.is_none()
                    && req.partition.is_none() =>
            {
                Ok("backup")
            }
            (Self::Write(req), Phase::BackedUp { digest, plan })
                if req.plan_id == idle.id
                    && req.plan_sha256 == *digest
                    && req.backup_id == plan.record.id() =>
            {
                Ok("write")
            }
            (Self::Restore(req), Phase::Inspected) if req.session_id == idle.id => Ok("restore"),
            _ => bail!("会话、计划、备份或操作顺序不匹配，请检查 lynx_job"),
        }
    }

    fn perform(
        self,
        app: &AppHandle,
        idle: Idle,
        job: &mut Job,
        dir: &Path,
    ) -> Result<(Value, Option<Idle>)> {
        let Idle {
            mut target,
            phase,
            id,
            ..
        } = idle;
        target.check(app)?;
        job.check()?;
        let s = &mut target.session;
        let mut step = |stage: &str, done, total| job.progress(stage, done, total);
        let (plan, plan_digest) = match self {
            #[cfg(all(windows, feature = "a1-early-consent"))]
            Self::Preauthorize(_) => {
                let result = job.preauthorize(app, &mut target, dir, &id)?;
                return Ok((result, Some(Idle::new(id, target, Phase::Inspected))));
            }
            Self::Plan(req) => {
                let selection = req.validate()?;
                let staged = engine::stage_update(
                    &mut s.loader,
                    dir,
                    &s.identity,
                    &req.image,
                    selection,
                    &mut step,
                )?;
                let plan_id = nonce();
                let mut view = staged.preview();
                s.loader.check()?;
                view["transport"] = json!(s.loader.name());
                view["read_only"] = json!(s.loader.read_only());
                view["plan_id"] = json!(plan_id);
                view["key"] = json!(s.key);
                view["target"] = json!(target.grant);
                view["backup_directory"] = json!(dir);
                view["mode"] = json!("preserve_data");
                view["expires_in_seconds"] = json!(TTL.as_secs());
                view["warning"] =
                    json!("p2 包含可写配置层，更新 p2 前先导出配置。p3 仅校验，不自动备份。");
                let digest = digest(&view)?;
                view["plan_sha256"] = json!(digest);
                return Ok((
                    view,
                    Some(Idle::new(
                        plan_id,
                        target,
                        Phase::Previewed { digest, staged },
                    )),
                ));
            }
            Self::Backup(req) => {
                if let Some(index) = req.partition {
                    let export = engine::export(&mut s.loader, dir, &s.identity, index, &mut step)?;
                    let mut view = json!(export);
                    view["transport"] = json!(s.loader.name());
                    view["read_only"] = json!(s.loader.read_only());
                    return Ok((view, None));
                }
                let (staged, sha) = match phase {
                    Phase::Previewed { digest, staged } => (Some(staged), Some(digest)),
                    Phase::Inspected => (None, None),
                    _ => bail!("请重新读取分区"),
                };
                let plan =
                    engine::snapshot(&mut s.loader, dir, &s.key, &s.identity, staged, &mut step)?;
                let mut view =
                    json!({"backup_id":plan.record.id(),"record":plan.record,"p3":"hash_only"});
                let read_only = s.loader.read_only();
                view["transport"] = json!(s.loader.name());
                view["backup_directory"] = json!(dir);
                view["p3_sha256"] = view["record"]["backup"]["hashes"]["p3"].clone();
                view["read_only"] = json!(read_only);
                let next = if let Some(digest) = sha.filter(|_| !read_only) {
                    view["plan_sha256"] = json!(digest);
                    view["plan_id"] = json!(id);
                    view["expires_in_seconds"] = json!(TTL.as_secs());
                    Some(Idle::new(id, target, Phase::BackedUp { digest, plan }))
                } else {
                    None
                };
                return Ok((view, next));
            }
            Self::Write(_) => {
                let Phase::BackedUp { digest, plan } = phase else {
                    bail!("需要已验证的备份")
                };
                (plan, digest)
            }
            Self::Restore(req) => {
                let plan = engine::prepare(
                    &mut s.loader,
                    dir,
                    &s.key,
                    &s.identity,
                    Action::Restore { id: req.backup_id },
                    &mut step,
                )?;
                let sha = plan.digest()?;
                (plan, sha)
            }
        };
        target.check(app)?;
        ensure!(!target.session.loader.read_only(), READ_ONLY_ERROR);
        #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
        let mut review = authorization::Review::new(
            dir,
            &target,
            plan.signed_full_update(
                &target.session.key,
                &target.session.identity,
                linux_ro::SECTORS,
            ),
        )?;
        #[cfg(all(windows, feature = "a1-early-consent"))]
        if let Some(id) = &target.preapproved {
            if plan.image_path().is_some() {
                // Never surprise a preauthorized caller with a late prompt or
                // silently accept a replacement grant after the long backup.
                review.require_grant(id)?;
            }
        }
        job.confirm(
            app,
            &target,
            &plan,
            &plan_digest,
            dir,
            #[cfg(all(windows, feature = "a1-remembered-upgrades"))]
            &mut review,
        )?;
        target.check(app)?;
        job.check()?;
        #[cfg(all(windows, feature = "a1-ram-maintenance"))]
        if let Source::Linux(device) = &mut target.session.loader {
            let record = linux_ro::ram::execute(device, dir, plan, &plan_digest, job, || {
                #[cfg(feature = "a1-remembered-upgrades")]
                review.recheck()?;
                Ok(())
            })?;
            let view = json!(record);
            #[cfg(feature = "a1-remembered-upgrades")]
            job.complete_review(&review, &view);
            return Ok((
                json!({"record":view,"transport":"linux-ram","mode":"Linux",
                "p3_before":view["backup"]["hashes"]["p3"],"p3_after":view["journal"]["verified"]["p3"],
                "rebooted":false}),
                None,
            ));
        }
        let key = &target.session.key;
        let grant = &target.grant;
        let (endpoint, loader) = match &mut target.session.loader {
            Source::Rock { endpoint, loader } => (endpoint, loader),
            #[cfg(all(windows, feature = "a1-ui-test"))]
            Source::Linux(_) => bail!(READ_ONLY_ERROR),
        };
        let record = engine::execute_checked(
            loader,
            dir,
            plan,
            &mut |stage, done, total| job.progress(stage, done, total),
            || {
                endpoint.check()?;
                grant.check(app, key).map_err(anyhow::Error::msg)
            },
        )?;
        Ok((
            json!({"record":record,"mode":"Loader","rebooted":false}),
            None,
        ))
    }
}

#[tauri::command]
pub fn imager_a1_mcp_task() -> Reply<Option<Value>> {
    jobs::local_view().map_err(error)
}

#[tauri::command]
pub fn imager_a1_mcp_cancel(id: String) -> Reply<()> {
    jobs::cancel_local(&id).map(|_| ())
}

#[tauri::command]
pub fn imager_a1_mcp_decide(
    id: String,
    digest: String,
    confirmation: String,
    acknowledged: bool,
) -> Reply<()> {
    jobs::approve(&id, &digest, &confirmation, acknowledged).map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fixed_a1_selections_and_signed_siblings() {
        let path = std::env::temp_dir().join("signed.img.gz");
        let mut p: PreviewArgs =
            serde_json::from_value(json!({"session_id":"s","image":path})).unwrap();
        assert_eq!(p.validate().unwrap(), Selection::Both);
        for (input, sel) in [
            (vec!["p1"], Selection::P1),
            (vec!["p2"], Selection::P2),
            (vec!["p1", "p2"], Selection::Both),
        ] {
            p.partitions = Some(input.into_iter().map(String::from).collect());
            assert_eq!(p.validate().unwrap(), sel);
        }
        for bad in [
            vec![],
            vec!["p3"],
            vec!["p1", "p1"],
            vec!["boot"],
            vec!["gap"],
            vec!["p1", "p2", "p3"],
        ] {
            p.partitions = Some(bad.into_iter().map(String::from).collect());
            assert!(p.validate().is_err());
        }
        p.partitions = None;
        p.mode = Some("full".into());
        assert!(p.validate().is_err());
        p.mode = None;
        p.manifest = Some(path.with_file_name("untrusted.json"));
        assert!(p.validate().is_err());
        assert!(serde_json::from_value::<WriteArgs>(
            json!({"plan_id":"p","plan_sha256":"sha","backup_id":"b","acknowledged":true})
        )
        .is_err());
        assert!(serde_json::from_value::<Restore>(
            json!({"session_id":"s","backup_id":"b","lba":0})
        )
        .is_err());
        assert!(
            serde_json::from_value::<BackupArgs>(json!({"session_id":"s","output_dir":"out"}))
                .is_err()
        );
    }
}
