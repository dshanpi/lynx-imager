use super::*;
use crate::{audit, ch347, hardware_monitor::HardwareMonitorState, hardware_safety};
use rmcp::schemars;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub(crate) mod meter;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PowerBinding {
    controller_id: String,
    gpio: u8,
    active_high: bool,
    #[serde(default)]
    pub(super) agent_control: bool,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadOnlyChange {
    expected: bool,
    enabled: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    On,
    Off,
}

impl PowerBinding {
    fn output(&self, action: Action) -> Result<(u8, bool), String> {
        if self.controller_id.trim().is_empty() || !(4..=7).contains(&self.gpio) {
            return Err("请选择有效的 LYNX Power 控制器和 GPIO4～GPIO7 通道".into());
        }
        Ok((
            1 << self.gpio,
            self.active_high == matches!(action, Action::On),
        ))
    }

    fn resolve(&self, devices: &[Value]) -> Result<u32, String> {
        let mut indices = devices
            .iter()
            .filter(|d| d["controllerId"].as_str() == Some(self.controller_id.as_str()))
            .filter_map(|d| u32::try_from(d["index"].as_u64()?).ok());
        let index = indices.next().ok_or("绑定的电源控制器已离线")?;
        if indices.next().is_some() {
            return Err("控制器标识重复，无法确定目标".into());
        }
        Ok(index)
    }
}

fn port_for_change<'a>(s: &'a Inner, name: &str) -> Result<&'a Port, String> {
    let port = s.config.ports.get(name).ok_or("烧录口已移除")?;
    if s.busy.contains(name) || s.reserved(name) {
        return Err("请等待烧录任务结束".into());
    }
    Ok(port)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn save_binding(
    s: &mut Inner,
    name: &str,
    physical: &str,
    target: Option<&debug_boards::BoardTarget>,
    expected: Option<&PowerBinding>,
    binding: Option<PowerBinding>,
    devices: &[Value],
    read_only: ReadOnlyChange,
) -> Result<(), String> {
    let port = port_for_change(s, name)?;
    let board = port.target_board(target)?;
    if port.physical != physical
        || board.power.as_ref() != expected
        || board.agent_power_read_only != read_only.expected
    {
        return Err("端口绑定已变化，请重新打开电源设置".into());
    }
    if let Some(b) = &binding {
        b.output(Action::On)?;
        if expected.is_none_or(|e| e.controller_id != b.controller_id || e.gpio != b.gpio) {
            b.resolve(devices)?;
        }
        for (owner, port) in &s.config.ports {
            for other in port.boards.values().flatten() {
                if other.id != board.id
                    && other
                        .power
                        .as_ref()
                        .is_some_and(|v| v.controller_id == b.controller_id && v.gpio == b.gpio)
                {
                    return Err(format!("GPIO{} 已绑定到 {owner} / {}", b.gpio, other.name));
                }
            }
        }
    }
    let mut config = s.config.clone();
    let saved = config.ports.get_mut(name).unwrap().board_mut(&board.id)?;
    saved.agent_power_read_only =
        read_only.enabled && binding.as_ref().is_some_and(|b| !b.agent_control);
    saved.power = binding;
    s.save(config)
}

fn require_enabled(s: &Inner) -> Result<(), String> {
    if s.config.power_control_enabled {
        Ok(())
    } else {
        Err("电源控制已关闭".into())
    }
}

// Switching off waits for any in-flight scan or GPIO command to release its device and DLL.
// Enabling/disabling only persists a preference; neither operation changes relay levels.
#[tauri::command]
pub async fn station_set_power_control(app: AppHandle, enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _activity = state(&app).2.lock().map_err(err)?;
        let mut s = lock(&app)?;
        let mut config = s.config.clone();
        config.power_control_enabled = enabled;
        s.save(config)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub async fn station_power_controllers(app: AppHandle) -> Result<Vec<Value>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _activity = state(&app).2.lock().map_err(err)?;
        require_enabled(&*lock(&app)?)?;
        ch347::commands::ch347_list_devices(app.clone(), app.state())
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub async fn station_bind_power(
    app: AppHandle,
    name: String,
    physical: String,
    target: Option<debug_boards::BoardTarget>,
    expected: Option<PowerBinding>,
    binding: Option<PowerBinding>,
    read_only: Option<ReadOnlyChange>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _activity = state(&app).2.lock().map_err(err)?;
        require_enabled(&*lock(&app)?)?;
        let devices = match (&binding, &expected) {
            (Some(b), old)
                if old
                    .as_ref()
                    .is_none_or(|e| e.controller_id != b.controller_id || e.gpio != b.gpio) =>
            {
                ch347::commands::ch347_list_devices(app.clone(), app.state())?
            }
            _ => Vec::new(),
        };
        save_binding(
            &mut *lock(&app)?,
            &name,
            &physical,
            target.as_ref(),
            expected.as_ref(),
            binding,
            &devices,
            read_only.unwrap_or_default(),
        )
    })
    .await
    .map_err(err)?
}

pub(super) fn authorized<'a>(
    s: &'a Inner,
    name: &str,
    target: Option<&debug_boards::BoardTarget>,
    agent: bool,
) -> Result<&'a PowerBinding, String> {
    require_enabled(s)?;
    let port = port_for_change(s, name)?;
    let binding = port
        .target_board(target)?
        .power
        .as_ref()
        .ok_or("此调试板未绑定电源")?;
    if !port.enabled {
        return Err("此端口已停用".into());
    }
    if agent && !binding.agent_control {
        return Err("此调试板未授权 Agent 控制电源".into());
    }
    Ok(binding)
}

#[tauri::command]
pub async fn station_power(
    app: AppHandle,
    name: String,
    action: Action,
    target: Option<debug_boards::BoardTarget>,
    expected: PowerBinding,
) -> Result<(), String> {
    operate(app, name, action, target, Some(expected), None).await
}

pub(super) async fn operate(
    app: AppHandle,
    name: String,
    action: Action,
    target: Option<debug_boards::BoardTarget>,
    expected: Option<PowerBinding>,
    session: Option<CancellationToken>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _activity = state(&app).2.lock().map_err(err)?;
        let agent = session.is_some();
        let (board_id, binding) = {
            let s = lock(&app)?;
            let binding = authorized(&s, &name, target.as_ref(), agent)?.clone();
            (
                s.config.ports[&name]
                    .target_board(target.as_ref())?
                    .id
                    .clone(),
                binding,
            )
        };
        if expected.as_ref().is_some_and(|e| *e != binding) {
            return Err("电源绑定已变化，请重新确认".into());
        }
        let (mask, high) = binding.output(action)?;
        hardware_safety::ensure_idle(&app, "切换电源")?;
        let safety = app.state::<hardware_safety::HardwareSafetyState>();
        let _guard = safety.try_begin("LYNX Power", "切换电源", &name)?;
        app.state::<Arc<HardwareMonitorState>>()
            .wait_until_released(Duration::from_secs(2))?;
        crate::flash_owner::check_ch347()?;
        let hw = app.state::<Arc<ch347::Ch347State>>();
        let index = binding.resolve(&ch347::commands::list_devices_core(&hw))?;
        let mut event = audit::AuditEventDraft {
            actor_type: if agent { "ai" } else { "user" }.into(),
            actor_id: if agent { "station-mcp" } else { "local-user" }.into(),
            category: "power".into(),
            action: "power_action_intended".into(),
            scope_type: "station_port".into(),
            scope_id: name.clone(),
            session_id: None,
            session_kind: None,
            session_title: None,
            end_session: false,
            correlation_id: Some(format!("power-{:032x}", rand::random::<u128>())),
            causation_id: None,
            result: "authorized".into(),
            error_code: None,
            summary: "执行端口电源操作".into(),
            metadata: json!({"action":action,"gpio":binding.gpio,"board":board_id,"target":target}),
        };
        audit::publish_required(&app, event.clone())?;
        let result = (|| {
            // Serialize the driver write with revocation, service shutdown and flash claims.
            // Audit storage uses the workbench DB, so publish outside this station lock.
            let s = lock(&app)?;
            if session
                .as_ref()
                .is_some_and(CancellationToken::is_cancelled)
            {
                return Err("MCP 连接已关闭".into());
            }
            if authorized(&s, &name, target.as_ref(), agent)? != &binding
                || s.config.ports[&name].target_board(target.as_ref())?.id != board_id
            {
                return Err("电源绑定已变化，请重新确认".into());
            }
            ch347::commands::write_bound_relay(&hw, index, &binding.controller_id, mask, high)
        })();
        event.action = "power_action_completed".into();
        event.result = if result.is_ok() { "success" } else { "failed" }.into();
        event.error_code = result
            .as_ref()
            .err()
            .map(|e| audit::machine_error_code(e, "POWER_ACTION_FAILED"));
        let _ = audit::publish(&app, event, audit::AuditRequirement::BestEffort);
        result
    })
    .await
    .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_identity_channel_and_polarity_determine_output() {
        let mut b = PowerBinding {
            controller_id: "usb-a".into(),
            gpio: 6,
            active_high: false,
            agent_control: false,
        };
        let devices = [
            json!({"index":0,"controllerId":"other"}),
            json!({"index":3,"controllerId":"usb-a"}),
        ];
        assert_eq!(b.resolve(&devices), Ok(3));
        assert!(b.resolve(&devices[..1]).is_err());
        assert!(b
            .resolve(&[devices[1].clone(), devices[1].clone()])
            .is_err());
        assert_eq!(b.output(Action::On), Ok((0x40, false)));
        assert_eq!(b.output(Action::Off), Ok((0x40, true)));
        b.gpio = 8;
        assert!(b.output(Action::On).is_err());
    }

    #[test]
    fn power_grant_is_local_to_the_bound_port_and_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.sqlite");
        let station = Station::open(&path).unwrap();
        let mut s = station.0.lock().unwrap();
        assert!(require_enabled(&s).is_err());
        s.config.power_control_enabled = true;
        let legacy = json!({"physical":"usb-a","routes":{},"selected":"","enabled":true,"agentFlash":true,"agentBind":true});
        for name in ["A", "B"] {
            s.config
                .ports
                .insert(name.into(), serde_json::from_value(legacy.clone()).unwrap());
        }
        debug_boards::initialize(&mut s.config);
        let devices = [json!({"index":0,"controllerId":"power-1"})];
        let b = PowerBinding {
            controller_id: "power-1".into(),
            gpio: 4,
            active_high: true,
            agent_control: false,
        };
        assert!(save_binding(
            &mut s,
            "A",
            "other",
            None,
            None,
            Some(b.clone()),
            &devices,
            Default::default()
        )
        .is_err());
        save_binding(
            &mut s,
            "A",
            "usb-a",
            None,
            None,
            Some(b.clone()),
            &devices,
            Default::default(),
        )
        .unwrap();
        assert!(authorized(&s, "A", None, false).is_ok());
        assert!(authorized(&s, "A", None, true).is_err());
        assert!(save_binding(
            &mut s,
            "B",
            "usb-a",
            None,
            None,
            Some(b.clone()),
            &devices,
            Default::default()
        )
        .is_err());
        let other = PowerBinding {
            gpio: 5,
            ..b.clone()
        };
        save_binding(
            &mut s,
            "B",
            "usb-a",
            None,
            None,
            Some(other),
            &devices,
            Default::default(),
        )
        .unwrap();
        let granted = PowerBinding {
            agent_control: true,
            ..b.clone()
        };
        save_binding(
            &mut s,
            "A",
            "usb-a",
            None,
            Some(&b),
            Some(granted.clone()),
            &[],
            Default::default(),
        )
        .unwrap();
        drop(s);
        drop(station);
        let station = Station::open(&path).unwrap();
        let mut s = station.0.lock().unwrap();
        assert_eq!(authorized(&s, "A", None, true), Ok(&granted));
        assert!(authorized(&s, "B", None, true).is_err());
        assert_eq!(
            mcp::port_listing(&s, None)["ports"]["A"]["power"]["gpio"],
            4
        );
        s.config.power_control_enabled = false;
        assert!(authorized(&s, "A", None, true).is_err());
        assert!(authorized(&s, "A", None, false).is_err());
        assert!(!mcp::port_listing(&s, None)["powerControlEnabled"]
            .as_bool()
            .unwrap());
        assert_eq!(
            s.config.ports["A"]
                .target_board(None)
                .unwrap()
                .power
                .as_ref(),
            Some(&granted)
        );
        s.config.power_control_enabled = true;
        s.busy.insert("A".into());
        assert!(authorized(&s, "A", None, true).is_err());
        s.busy.clear();
        s.config.ports.get_mut("A").unwrap().enabled = false;
        assert!(authorized(&s, "A", None, true).is_err());
        assert!(save_binding(
            &mut s,
            "A",
            "usb-a",
            None,
            Some(&b),
            None,
            &[],
            Default::default()
        )
        .is_err());
        save_binding(
            &mut s,
            "A",
            "usb-a",
            None,
            Some(&granted),
            None,
            &[],
            Default::default(),
        )
        .unwrap();
        assert!(
            s.config.ports["A"].agent_flash
                && s.config.ports["A"]
                    .target_board(None)
                    .unwrap()
                    .power
                    .is_none()
        );
    }
}
