//! Serial wiring only. Neither a device handshake nor a grant to operate hardware.
use super::*;
use crate::serial::commands::{enumerate_ports, SerialIdentity, SerialPortInfo};
use rmcp::schemars;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    port: String,
    product: String,
    /// Stable debug board id, not a user-visible label or list position.
    board: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Change {
    target: Target,
    physical: String,
    /// bindingId returned by lynx_serial_ports, including when unbound.
    expected_binding_id: String,
    serial: String,
    device_id: String,
    #[serde(default)]
    check_only: bool,
}

fn fingerprint(value: &impl Serialize) -> String {
    // Only built-in serializable fields (no maps with non-string keys).
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).expect("serial fields"))
    )
}

fn identity(device: &SerialPortInfo) -> SerialIdentity {
    SerialIdentity {
        port: device.name.clone(),
        vid: device.vid,
        pid: device.pid,
        serial_number: device.serial_number.clone(),
        interface_number: device.interface_number,
    }
}

struct Current<'a> {
    port: &'a Port,
    board: &'a debug_boards::DebugBoard,
    binding_id: String,
}

fn current<'a>(s: &'a Inner, target: &Target) -> Result<Current<'a>, String> {
    let p = s
        .config
        .ports
        .get(&target.port)
        .ok_or("SERIAL_TARGET · 未找到烧录端口")?;
    if !p.enabled || !p.agent_serial {
        return Err(
            "SERIAL_DENIED · 请启用烧录端口，在端口管理中勾选「允许 Agent 修改串口」并保存".into(),
        );
    }
    if !s.busy.is_empty() || s.batch.is_some() || !s.device_targets.is_empty() {
        return Err("SERIAL_BUSY · 烧录任务或批次进行中".into());
    }
    let recipe = s
        .config
        .recipes
        .get(&target.product)
        .filter(|r| r.name == target.product && !r.name.is_empty() && p.selected == r.name)
        .ok_or("SERIAL_TARGET · 请核对当前选中的烧录配置")?;
    let route = p
        .routes
        .get(&target.product)
        .filter(|r| !r.is_empty() && !p.physical.is_empty())
        .ok_or("SERIAL_TARGET · 缺少已绑定的物理端口或配置")?;
    let board = p
        .boards
        .get(&target.product)
        .and_then(|group| {
            group
                .iter()
                .find(|b| !b.id.is_empty() && b.id == target.board)
        })
        .ok_or("SERIAL_TARGET · 请使用当前配置下的调试板 ID")?;
    if p.boards
        .values()
        .flatten()
        .filter(|b| b.id == target.board)
        .count()
        != 1
    {
        return Err("SERIAL_TARGET · 调试板 ID 不唯一".into());
    }
    let binding_id = fingerprint(&(
        target,
        &p.physical,
        route,
        &recipe.model,
        &recipe.chip_model,
        &recipe.medium,
        &recipe.kind,
        &board.name,
        &board.serial,
    ));
    Ok(Current {
        port: p,
        board,
        binding_id,
    })
}

fn snapshot(t: &Target, c: &Current<'_>, devices: &[SerialPortInfo]) -> Value {
    json!({"target":t, "physical":c.port.physical, "boardName":c.board.name, "bindingId":c.binding_id,
        "serial":c.board.serial.as_ref().map(|id| serial_binding::report(id,Some(devices))),
        "verification":"enumeration_only"})
}

fn conflict(s: &Inner, t: &Target, id: &SerialIdentity) -> bool {
    s.config.ports.iter().any(|(name, p)| {
        p.boards.values().flatten().any(|b| {
            (name != &t.port || b.id != t.board)
                && b.serial.as_ref().is_some_and(|other| {
                    same_node(&other.port, &id.port)
                        || (!id.serial_number.is_empty()
                            && id.interface_number.is_some()
                            && other.serial_number == id.serial_number
                            && other.vid == id.vid
                            && other.pid == id.pid
                            && other.interface_number == id.interface_number)
                })
        })
    })
}

fn same_node(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn unique(devices: &[SerialPortInfo], port: &str) -> bool {
    devices.iter().filter(|d| same_node(&d.name, port)).count() == 1
}

fn query(
    s: &Inner,
    t: &Target,
    devices: &[SerialPortInfo],
    opened: &[String],
) -> Result<Value, String> {
    let c = current(s, t)?;
    let mut out = snapshot(t, &c, devices);
    out["candidates"] = Value::Array(
        devices
            .iter()
            .map(|d| {
                let id = identity(d);
                json!({"port":d.name,"deviceId":fingerprint(&id),"vid":d.vid,"pid":d.pid,
            "interfaceNumber":d.interface_number,"description":d.description,
            "ambiguous":!unique(devices,&d.name),"boundElsewhere":conflict(s,t,&id),
            "openInLynx":opened.iter().any(|n|same_node(n,&d.name))})
            })
            .collect(),
    );
    Ok(out)
}

fn change(
    s: &mut Inner,
    req: &Change,
    devices: &[SerialPortInfo],
    opened: &[String],
    lifetime: &CancellationToken,
) -> Result<Value, String> {
    let t = &req.target;
    let c = current(s, t)?;
    if req.physical != c.port.physical || req.expected_binding_id != c.binding_id {
        return Err("SERIAL_STALE · 目标或原串口绑定已变化，请重新调用 lynx_serial_ports".into());
    }
    let device = devices
        .iter()
        .find(|d| d.name == req.serial && !d.name.is_empty())
        .ok_or("SERIAL_OFFLINE · 指定串口已离线，请重新枚举")?;
    if !unique(devices, &req.serial) {
        return Err("SERIAL_AMBIGUOUS · 同名串口不唯一".into());
    }
    let id = identity(device);
    if req.device_id != fingerprint(&id) {
        return Err("SERIAL_DEVICE_CHANGED · 串口设备或接口已变化，请重新枚举".into());
    }
    if conflict(s, t, &id) {
        return Err("SERIAL_CONFLICT · 串口已绑定其他调试板".into());
    }
    let old = c.board.serial.clone();
    if opened
        .iter()
        .any(|n| same_node(n, &id.port) || old.as_ref().is_some_and(|o| same_node(n, &o.port)))
    {
        return Err("SERIAL_BUSY · LYNX 正在使用原串口或目标串口".into());
    }
    if lifetime.is_cancelled() {
        return Err("SERIAL_STOPPED · MCP 服务已停止".into());
    }
    let different = old.as_ref() != Some(&id);
    let changed = !req.check_only && different;
    if changed {
        let target = debug_boards::BoardTarget {
            product: t.product.clone(),
            board: t.board.clone(),
        };
        serial_binding::save_binding(
            s,
            &t.port,
            &req.physical,
            Some(&target),
            old.as_ref(),
            Some(id.clone()),
            devices,
        )
        .map_err(|e| format!("SERIAL_SAVE · {e}"))?;
    }
    // Read the committed configuration, never echo the requested assignment as saved.
    let saved = current(s, t)?;
    let mut result = snapshot(t, &saved, devices);
    result["previousSerial"] = json!(old.as_ref().map(|s| &s.port));
    result["checkOnly"] = json!(req.check_only);
    result["changed"] = json!(changed);
    result["wouldChange"] = json!(different);
    result["candidate"] = serial_binding::report(&id, Some(devices));
    if !req.check_only {
        log::info!(
            "MCP lynx_bind_serial target={t:?} previous={:?} new={:?} changed={changed}",
            old.as_ref().map(|v| &v.port),
            id.port
        );
    }
    Ok(result)
}

// These are the same per-user, exclusive Windows locks held for the lifetime
// of the separate Linux RAM maintenance processes. Never inspect their DBs.
#[cfg(windows)]
fn maintenance_guards(root: &Path, identifier: &str) -> Result<Vec<std::fs::File>, String> {
    use std::os::windows::fs::OpenOptionsExt;
    [".a1-ram-r4", ".a1-ram-r5"]
        .into_iter()
        .map(|suffix| {
            let dir = root.join(format!("{identifier}{suffix}"));
            std::fs::create_dir_all(&dir).map_err(|_| "SERIAL_BUSY · 无法检查维护会话")?;
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(dir.join("maintenance.lock"))
                .map_err(|_| "SERIAL_BUSY · 维护实例正在运行或无法取得维护锁".into())
        })
        .collect()
}

pub(super) enum Request {
    Query(Target),
    Bind(Change),
}

pub(super) async fn run(
    app: AppHandle,
    lifetime: CancellationToken,
    request: Request,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (t, req) = match &request {
            Request::Query(t) => (t, None),
            Request::Bind(r) => (&r.target, Some(r)),
        };
        let result = handle(&app, &lifetime, t, req);
        if let Err(e) = &result {
            log::warn!(
                "MCP serial change={} rejected={}",
                req.is_some(),
                error_code(e)
            );
        }
        if let Some(r) = req.filter(|r| !r.check_only) {
            record(&app, r, &result);
        }
        result.map(|v| v.to_string())
    })
    .await
    .map_err(err)?
}

fn error_code(e: &str) -> String {
    crate::audit::machine_error_code(e.split_whitespace().next().unwrap_or(""), "SERIAL_FAILED")
}

// The audit sink uses the workbench DB. Publish only after releasing station and hardware locks.
fn record(app: &AppHandle, req: &Change, result: &Result<Value, String>) {
    use crate::audit::{publish, AuditEventDraft, AuditRequirement};
    let saved = result.as_ref().ok();
    let event = AuditEventDraft {
        actor_type: "ai".into(),
        actor_id: "station-mcp".into(),
        category: "serial".into(),
        action: "serial.binding".into(),
        scope_type: "station_port".into(),
        scope_id: req.target.port.chars().take(100).collect(),
        session_id: None,
        session_kind: None,
        session_title: None,
        end_session: false,
        correlation_id: None,
        causation_id: None,
        result: if saved.is_some() { "success" } else { "failed" }.into(),
        error_code: result.as_ref().err().map(|e| error_code(e)),
        summary: "Agent 修改调试串口".into(),
        metadata: json!({
            "target":saved.map(|v|&v["target"]),
            "previous":saved.map(|v|&v["previousSerial"]),
            "serial":saved.map(|v|&v["serial"]["port"]),
            "changed":saved.map(|v|&v["changed"])
        }),
    };
    let _ = publish(app, event, AuditRequirement::BestEffort);
}

fn handle(
    app: &AppHandle,
    lifetime: &CancellationToken,
    t: &Target,
    req: Option<&Change>,
) -> Result<Value, String> {
    if cfg!(all(windows, feature = "a1-ui-test")) || lifetime.is_cancelled() {
        return Err("SERIAL_STOPPED · 此实例不提供串口管理".into());
    }
    // Reject unauthorized callers before enumeration. Recheck under the station
    // lock after discovery, holding hardware exclusion through the actual save.
    current(&*lock(app)?, t)?;
    crate::hardware_safety::ensure_idle(app, "检查串口绑定")?;
    let safety = app.state::<crate::hardware_safety::HardwareSafetyState>();
    let _guard = safety.try_begin("串口", "检查串口绑定", "serial")?;
    #[cfg(windows)]
    let _maintenance = if req.is_some_and(|v| !v.check_only) {
        Some(maintenance_guards(
            &dirs::data_local_dir().ok_or("SERIAL_BUSY · 无法检查维护目录")?,
            &app.config().identifier,
        )?)
    } else {
        None
    };
    let devices = enumerate_ports().map_err(|e| format!("SERIAL_SCAN · {e}"))?;
    let serial = app.state::<Arc<crate::serial::SerialState>>();
    let mut s = lock(app)?;
    let ports = serial
        .ports
        .try_lock()
        .map_err(|_| "SERIAL_BUSY · 串口状态繁忙")?;
    let opened = ports.keys().cloned().collect::<Vec<_>>();
    if lifetime.is_cancelled() {
        return Err("SERIAL_STOPPED · MCP 服务已停止".into());
    }
    match req {
        Some(r) => change(&mut s, r, &devices, &opened, lifetime),
        None => query(&s, t, &devices, &opened),
    }
}
