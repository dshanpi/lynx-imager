//! One local opt-in for the paired A1. No grant or revocation RPC.
//! The RAM host and the standalone manager share the same exclusive lock.
use super::*;
use serde::Serialize;
use std::{fs, io::Write};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    },
};

const FILE: &str = "a1-consent-v1.dpapi";
pub(crate) const SUFFIX: &str = ".a1-ram-r5";

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Grant {
    id: String,
    created_at: u64,
    original_job: String,
    scope: Value,
}

// Only use user-scoped DPAPI, never LOCAL_MACHINE. A corrupted record cannot
// become consent. No plaintext sidecar, tokens or private keys are required.
fn dpapi(bytes: &mut [u8], seal: bool) -> Result<Vec<u8>> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= 65536,
        "授权文件大小异常"
    );
    let src = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_mut_ptr(),
    };
    let mut dst = CRYPT_INTEGER_BLOB::default();
    // SAFETY: src remains live across the synchronous call. Win32 owns the output
    // until LocalFree and reports the byte count on success.
    unsafe {
        if seal {
            CryptProtectData(
                &src,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )?;
        } else {
            CryptUnprotectData(
                &src,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )?;
        }
        ensure!(!dst.pbData.is_null(), "授权数据为空");
        let output = std::slice::from_raw_parts(dst.pbData, dst.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(dst.pbData.cast())));
        Ok(output)
    }
}

fn load(home: &Path) -> Result<Option<Grant>> {
    let path = home.join(FILE);
    let info = match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    ensure!(info.is_file() && info.len() <= 65536, "授权文件异常");
    let grant: Grant = serde_json::from_slice(&dpapi(&mut fs::read(path)?, false)?)?;
    ensure!(
        grant.id.len() == 32
            && grant.id.bytes().all(|c| c.is_ascii_hexdigit())
            && grant.created_at > 0
            && grant.original_job.starts_with("a1-"),
        "授权记录无效"
    );
    Ok(Some(grant))
}

impl Grant {
    fn save(&self, home: &Path) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(home)?;
        file.write_all(&dpapi(&mut serde_json::to_vec(self)?, true)?)?;
        file.as_file().sync_all()?;
        file.persist(home.join(FILE))?;
        Ok(())
    }
}

fn revoke(home: &Path) -> Result<()> {
    fs::remove_file(home.join(FILE))?;
    Ok(())
}

fn scope(grant: &Value, pairing: &Value, identity: &str) -> Result<Value> {
    // Identity includes capacity, MBR and p3 UUID. Boot ID and release-specific
    // hashes are revalidated for every job and deliberately excluded here.
    Ok(json!({
        "schema":"lynx.r5.a1.preserve.v1","transport":"linux-ram",
        "board":"DshanPi-A1","chip":"RK3576","storage":"emmc-user",
        "grant":grant,"usb_chain":[8],"serial_port":pairing["serial_port"],
        "device":pairing["device"],"cid_sha256":pairing["cid_sha256"],
        "mbr_sha256":pairing["mbr_sha256"],"identity":identity,
        "sectors":linux_ro::SECTORS,"ranges":Selection::Both.ranges(linux_ro::SECTORS),
        "key_spki_sha256":engine::signing_key_sha256()?,
        "policy":engine::preservation_policy(),"mode":"preserve_data",
        "backup":"full_boot_gap_p1_p2_and_p3_sha256","readback":"all_five_sha256"
    }))
}

pub(super) struct Review {
    home: PathBuf,
    scope: Value,
    prior: Option<Grant>,
    reason: &'static str,
    requested: bool,
}
impl Review {
    #[cfg(feature = "a1-early-consent")]
    pub(super) fn paired(dir: &Path, target: &Target) -> Result<Self> {
        let Source::Linux(device) = &target.session.loader else {
            bail!("需要 A1 Linux RAM 配对")
        };
        ensure!(device.name() == "linux-ram", "仅限 A1 RAM 维护通道");
        let scope = scope(
            &json!(target.grant),
            &device.summary(),
            &target.session.identity,
        )?;
        Ok(Self::lookup(
            dir.parent().context("缺少 R5 用户目录")?,
            scope,
        ))
    }

    #[cfg(feature = "a1-early-consent")]
    pub(super) fn require_grant(&self, id: &str) -> Result<()> {
        ensure!(
            self.prior.as_ref().is_some_and(|g| g.id == id),
            "A1_CONSENT_CHANGED · 提前授权已失效，本次不写入"
        );
        self.recheck()
    }

    #[cfg(feature = "a1-early-consent")]
    pub(super) fn enroll(&mut self, approval: &jobs::LocalConsent) -> Result<()> {
        ensure!(
            self.status()?["can_remember"] == true
                && approval.scope_sha256() == digest(&self.scope)?,
            "提前授权范围已变化"
        );
        let grant = Grant {
            id: nonce(),
            created_at: now(),
            original_job: approval.job_id().into(),
            scope: self.scope.clone(),
        };
        grant.save(&self.home)?;
        self.prior = Some(grant);
        self.reason = "matched";
        self.recheck()
    }

    #[cfg(feature = "a1-early-consent")]
    pub(super) fn early_audit(&self, enrolled: bool) -> Result<Value> {
        self.recheck()?;
        ensure!(self.remembered(), "缺少已核验授权");
        let mut audit = self.status()?;
        audit["scope"] = self.scope.clone();
        audit["mode"] = json!(if enrolled {
            "local_preauthorization"
        } else {
            "remembered"
        });
        audit["saved"] = json!(enrolled);
        audit["decided_at"] = json!(now());
        Ok(audit)
    }

    pub(super) fn new(dir: &Path, target: &Target, eligible: bool) -> Result<Self> {
        let home = dir.parent().context("缺少 R5 用户目录")?;
        let current = match &target.session.loader {
            Source::Linux(device)
                if eligible && device.name() == "linux-ram" && !device.read_only() =>
            {
                // target.check has already validated the live unique USB8 route,
                // saved permission and pinned serial proof.
                scope(
                    &json!(target.grant),
                    &device.summary(),
                    &target.session.identity,
                )?
            }
            _ => Value::Null,
        };
        Ok(Self::lookup(home, current))
    }

    fn lookup(home: &Path, scope: Value) -> Self {
        let (prior, reason) = if scope.is_null() {
            (None, "ineligible")
        } else {
            match load(home) {
                Ok(Some(g)) if g.scope == scope => (Some(g), "matched"),
                Ok(Some(_)) => (None, "scope_mismatch"),
                Ok(None) => (None, "not_enrolled"),
                Err(_) => (None, "invalid_record"),
            }
        };
        Self {
            home: home.into(),
            scope,
            prior,
            reason,
            requested: false,
        }
    }

    pub(super) fn status(&self) -> Result<Value> {
        let mut status = json!({"matched":self.prior.is_some(),"reason":self.reason,
            "can_remember":matches!(self.reason,"not_enrolled"|"scope_mismatch"),
            "restore_requires_local_confirmation":true});
        if !self.scope.is_null() {
            status["scope_sha256"] = json!(digest(&self.scope)?);
            status["key_spki_sha256"] = self.scope["key_spki_sha256"].clone();
        }
        if let Some(g) = &self.prior {
            status["grant_id"] = json!(g.id);
            status["created_at"] = json!(g.created_at);
            status["original_job"] = json!(g.original_job);
        }
        Ok(status)
    }

    pub(super) fn remembered(&self) -> bool {
        self.prior.is_some()
    }

    pub(super) fn decision(&mut self, remember: bool, view: &Value) -> Result<Value> {
        let mut audit = self.status()?;
        ensure!(
            !remember || audit["can_remember"] == true,
            "此任务不可记住授权"
        );
        self.requested = remember;
        let mode = if self.remembered() {
            "remembered"
        } else if remember {
            "local_remember"
        } else {
            "local_once"
        };
        audit["mode"] = json!(mode);
        audit["decided_at"] = json!(now());
        audit["scope"] = self.scope.clone();
        for k in ["job_id", "plan_sha256", "source_sha256", "backup_id"] {
            audit[k] = view[k].clone();
        }
        Ok(audit)
    }

    pub(super) fn recheck(&self) -> Result<()> {
        if let Some(grant) = &self.prior {
            ensure!(
                load(&self.home)?.as_ref() == Some(grant),
                "A1_CONSENT_CHANGED · 免重复确认授权已改变，停止执行"
            );
        }
        Ok(())
    }

    // Called only after the engine durably completed the write and readback.
    // A consent storage failure must not turn an UPDATED disk into a failed job.
    pub(super) fn complete(&self, record: &Value, audit: &mut Value, active: bool) {
        if !self.requested {
            return;
        }
        audit["saved"] = json!(false);
        let j = &record["journal"];
        let hashes = &record["backup"]["hashes"];
        let verified = &j["verified"];
        if !active
            || j["status"] != "UPDATED"
            || j["touched"] != json!(["p2", "p1"])
            || audit["backup_id"] != record["backup"]["id"]
            || !["boot", "gap", "p1", "p2", "p3"]
                .iter()
                .all(|k| verified[*k].as_str().is_some_and(|h| h.len() == 64))
            || ["boot", "gap", "p3"]
                .iter()
                .any(|k| hashes[*k] != verified[*k])
        {
            audit["save_error"] = json!("CONSENT_NOT_COMMITTED");
            return;
        }
        let g = Grant {
            id: nonce(),
            created_at: now(),
            original_job: audit["job_id"].as_str().unwrap_or_default().into(),
            scope: self.scope.clone(),
        };
        if g.save(&self.home).is_err() {
            audit["save_error"] = json!("CONSENT_STORAGE_FAILED");
            return;
        }
        audit["saved"] = json!(true);
        audit["grant_id"] = json!(g.id);
        audit["created_at"] = json!(g.created_at);
        audit["original_job"] = json!(g.original_job);
    }
}

// Read-only local inventory. Only a live inspection can test scope equality.
pub(crate) fn inventory(home: &Path) -> Value {
    match load(home) {
        Ok(None) => json!({"stored":false,"reason":"not_enrolled"}),
        Err(_) => json!({"stored":false,"reason":"invalid_record"}),
        Ok(Some(g)) => json!({"stored":true,"reason":"stored","grant_id":g.id,
            "serial_port":g.scope["serial_port"],"required_serial_port":linux_ro::SERIAL_PORT,
            "created_at":g.created_at,"original_job":g.original_job,
            "key_spki_sha256":g.scope["key_spki_sha256"],"scope_sha256":digest(&g.scope).ok()}),
    }
}

// Standalone native UI: no WebView, bridge, station, job or MCP service.
pub(crate) fn manage(home: &Path) -> Result<()> {
    use windows::{core::HSTRING, Win32::UI::WindowsAndMessaging::*};
    let message = |text: &str, flags| unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from("LYNX Imager · A1 升级授权"),
            flags,
        )
    };
    let Ok(_lock) = exclusive(home) else {
        message(
            "无法独占授权目录。请先结束 R5 或 R6 维护会话。",
            MB_ICONWARNING,
        );
        return Ok(());
    };
    let details = match load(home) {
        Ok(None) => {
            message(
                "未记住升级授权。每次写入和恢复都需要本机确认。",
                MB_ICONINFORMATION,
            );
            return Ok(());
        }
        Err(_) => "授权文件无效，已禁用免重复确认。".to_owned(),
        Ok(Some(g)) => {
            let s = &g.scope;
            format!("DshanPi A1 · RK3576 eMMC · USB 8\n已授权串口  {}  ·  本版要求  {}\n{} / {}\nCID SHA-256  {}\nMBR SHA-256  {}\n签名密钥 SHA-256  {}\n授权编号  {}\n首次任务  {}\n\n仅允许同密钥签名的保数据升级（p2 → p1）。保留 p3。恢复仍需确认。",
                s["serial_port"].as_str().unwrap_or("未知"),linux_ro::SERIAL_PORT,
                s["grant"]["port"].as_str().unwrap_or_default(),s["grant"]["product"].as_str().unwrap_or_default(),
                s["cid_sha256"].as_str().unwrap_or_default(),s["mbr_sha256"].as_str().unwrap_or_default(),
                s["key_spki_sha256"].as_str().unwrap_or_default(),g.id,g.original_job)
        }
    };
    if message(
        &format!("{details}\n\n撤销此授权？选择“否”保持不变。"),
        MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
    ) == IDYES
    {
        if revoke(home).is_ok() {
            message("已撤销。下次升级需要本机确认。", MB_ICONINFORMATION);
        } else {
            message("未能撤销，请检查文件权限。", MB_ICONERROR);
            bail!("无法撤销");
        }
    }
    Ok(())
}

pub(crate) fn exclusive(home: &Path) -> Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    engine::directory(home)?;
    Ok(fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(home.join("maintenance.lock"))?)
}

#[cfg(test)]
mod tests;
