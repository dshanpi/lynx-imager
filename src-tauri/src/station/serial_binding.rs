use super::*;
use crate::serial::commands::{serial_list_ports, SerialIdentity, SerialPortInfo};

fn matches(identity: &SerialIdentity, port: &SerialPortInfo) -> bool {
    identity.port == port.name
        && identity.vid == port.vid
        && identity.pid == port.pid
        && identity.serial_number == port.serial_number
        && identity.interface_number == port.interface_number
}

/// Report the operator's saved pairing even when hardware discovery is unavailable.
pub(super) fn report(identity: &SerialIdentity, ports: Option<&[SerialPortInfo]>) -> Value {
    let status = match ports {
        None => "unknown",
        Some(ports) if ports.iter().any(|p| matches(identity, p)) => "online",
        Some(_) => "offline",
    };
    json!({"port": identity.port, "status": status})
}

#[tauri::command]
pub async fn station_bind_serial(
    app: AppHandle,
    name: String,
    physical: String,
    target: Option<debug_boards::BoardTarget>,
    expected: Option<SerialIdentity>,
    serial: Option<SerialIdentity>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let available = if serial.is_some() {
            serial_list_ports(app.clone())?
        } else {
            Vec::new()
        };
        save_binding(
            &mut *lock(&app)?,
            &name,
            &physical,
            target.as_ref(),
            expected.as_ref(),
            serial,
            &available,
        )
    })
    .await
    .map_err(err)?
}

pub(super) fn save_binding(
    state: &mut Inner,
    name: &str,
    physical: &str,
    target: Option<&debug_boards::BoardTarget>,
    expected: Option<&SerialIdentity>,
    serial: Option<SerialIdentity>,
    available: &[SerialPortInfo],
) -> Result<(), String> {
    let port = state.config.ports.get(name).ok_or("此烧录口已移除")?;
    if port.physical != physical {
        return Err("烧录口已变化，请重新选择".into());
    }
    if state.reserved(name) || state.busy.contains(name) {
        return Err("请等待端口任务结束".into());
    }
    let board = port.target_board(target)?;
    if target.is_some() && board.serial.as_ref() != expected {
        return Err("串口绑定已变化，请刷新".into());
    }
    if let Some(id) = &serial {
        if !available.iter().any(|p| matches(id, p)) {
            return Err("串口已断开或设备已变化，请刷新串口列表".into());
        }
        for (owner, port) in &state.config.ports {
            for other in port.boards.values().flatten() {
                if other.id != board.id && other.serial.as_ref().is_some_and(|s| s.port == id.port)
                {
                    return Err(format!("{} 已绑定到 {owner} / {}", id.port, other.name));
                }
            }
        }
    }
    let mut config = state.config.clone();
    config
        .ports
        .get_mut(name)
        .unwrap()
        .board_mut(&board.id)?
        .serial = serial;
    state.save(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_is_unique_persistent_and_reported_with_its_board() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.sqlite");
        let identity = SerialIdentity {
            port: "COM7".into(),
            vid: 0x10c4,
            pid: 0xea60,
            serial_number: "adapter-A".into(),
            interface_number: None,
        };
        let mut device = SerialPortInfo {
            name: identity.port.clone(),
            vid: identity.vid,
            pid: identity.pid,
            serial_number: identity.serial_number.clone(),
            interface_number: None,
            description: String::new(),
            manufacturer: String::new(),
        };
        {
            let station = Station::open(&path).unwrap();
            let mut s = station.0.lock().unwrap();
            // Upgrade a port saved by a version without serial pairings.
            let old = json!({"physical":"usb-a","routes":{"test":"9.2"},"selected":"test",
                "enabled":true,"agentFlash":true,"agentBind":false});
            s.config
                .ports
                .insert("A".into(), serde_json::from_value(old).unwrap());
            s.config.ports.insert("B".into(), Port::default());
            s.config.recipes.insert(
                "test".into(),
                serde_json::from_value(json!({
                    "name":"test","kind":"openrockcli","model":"RK3576","medium":"eMMC",
                    "image":"disk.img","options":{}
                }))
                .unwrap(),
            );
            debug_boards::initialize(&mut s.config);
            assert!(mcp::port_listing(&s, None)["ports"]["A"]["serial"].is_null());
            assert!(save_binding(
                &mut s,
                "A",
                "usb-a",
                None,
                None,
                Some(identity.clone()),
                &[]
            )
            .is_err());
            let online = std::slice::from_ref(&device);
            assert!(save_binding(
                &mut s,
                "A",
                "other",
                None,
                None,
                Some(identity.clone()),
                online
            )
            .is_err());
            save_binding(
                &mut s,
                "A",
                "usb-a",
                None,
                None,
                Some(identity.clone()),
                online,
            )
            .unwrap();
            assert!(
                save_binding(&mut s, "B", "", None, None, Some(identity.clone()), online).is_err()
            );
            s.busy.insert("A".into());
            assert!(save_binding(&mut s, "A", "usb-a", None, None, None, &[]).is_err());
        }
        let reopened = Station::open(&path).unwrap();
        let mut s = reopened.0.lock().unwrap();
        let result = mcp::port_listing(&s, Some(std::slice::from_ref(&device)));
        let board = &result["ports"]["A"];
        assert_eq!(board["physical"], "usb-a");
        assert_eq!(board["model"], "RK3576");
        assert_eq!(board["serial"], json!({"port":"COM7","status":"online"}));
        assert_eq!(
            mcp::port_listing(&s, None)["ports"]["A"]["serial"]["status"],
            "unknown"
        );
        device.serial_number = "different-adapter".into();
        assert_eq!(report(&identity, Some(&[device]))["status"], "offline");
        assert_eq!(report(&identity, Some(&[]))["status"], "offline");
        save_binding(&mut s, "A", "usb-a", None, None, None, &[]).unwrap();
        let cleared = mcp::port_listing(&s, Some(&[]));
        assert!(cleared["ports"]["A"]["serial"].is_null());
        assert_eq!(cleared["ports"]["A"]["routes"]["test"], "9.2");
    }
}
