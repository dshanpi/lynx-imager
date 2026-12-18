use super::*;
use crate::serial::commands::SerialIdentity;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugBoard {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) serial: Option<SerialIdentity>,
    pub(super) power: Option<power::PowerBinding>,
    // Keep the extra grant outside the legacy, deny_unknown_fields power record.
    #[serde(default)]
    pub(super) agent_power_read_only: bool,
}

impl DebugBoard {
    pub(super) fn can_read_power(&self) -> bool {
        self.power
            .as_ref()
            .is_some_and(|b| b.agent_control || self.agent_power_read_only)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BoardTarget {
    pub(super) product: String,
    pub(super) board: String,
}

fn new_board(name: String) -> DebugBoard {
    DebugBoard {
        id: format!("{:032x}", rand::random::<u128>()),
        name,
        ..Default::default()
    }
}

pub(super) fn initialize(config: &mut Config) -> bool {
    let mut changed = false;
    for port in config.ports.values_mut() {
        // Historically factory-only ports could have wiring without a selected recipe.
        if !port.selected.is_empty() && !port.boards.contains_key(&port.selected) {
            if let Some(unassigned) = port.boards.remove("") {
                port.boards.insert(port.selected.clone(), unassigned);
                changed = true;
            }
        }
        for product in port.routes.keys().chain(std::iter::once(&port.selected)) {
            let group = port.boards.entry(product.clone()).or_default();
            if group.is_empty() {
                group.push(new_board("板 1".into()));
                changed = true;
            }
        }
        if port.serial.is_some() || port.power.is_some() {
            let board = &mut port.boards.get_mut(&port.selected).unwrap()[0];
            board.serial = port.serial.take();
            board.power = port.power.take();
            board.agent_power_read_only = false;
            changed = true;
        }
    }
    changed
}

impl Port {
    pub(super) fn target_board(&self, target: Option<&BoardTarget>) -> Result<&DebugBoard, String> {
        if let Some(t) = target {
            self.boards
                .get(&t.product)
                .and_then(|rows| rows.iter().find(|b| b.id == t.board))
                .ok_or_else(|| "调试板已变化，请刷新绑定".into())
        } else {
            let mut all = self.boards.values().flatten();
            let board = all.next().ok_or("未绑定调试板")?;
            if all.next().is_some() {
                return Err("有多块调试板，请指定 product 和 board".into());
            }
            Ok(board)
        }
    }

    pub(super) fn board_mut(&mut self, id: &str) -> Result<&mut DebugBoard, String> {
        self.boards
            .values_mut()
            .flatten()
            .find(|b| b.id == id)
            .ok_or_else(|| "调试板已移除".into())
    }
}

#[tauri::command]
pub fn station_debug_board(
    app: AppHandle,
    name: String,
    physical: String,
    product: String,
    label: String,
    remove: Option<String>,
) -> Result<(), String> {
    edit_board(
        &mut *lock(&app)?,
        &name,
        &physical,
        &product,
        &label,
        remove.as_deref(),
    )
}

fn edit_board(
    s: &mut Inner,
    name: &str,
    physical: &str,
    product: &str,
    label: &str,
    remove: Option<&str>,
) -> Result<(), String> {
    if s.busy.contains(name) || s.reserved(name) {
        return Err("请等待烧录任务结束".into());
    }
    let mut c = s.config.clone();
    let port = c
        .ports
        .get_mut(name)
        .filter(|p| p.physical == physical)
        .ok_or("烧录端口已变化")?;
    let boards = port.boards.get_mut(product).ok_or("此端口未绑定该配置")?;
    if let Some(id) = remove {
        let i = boards
            .iter()
            .position(|b| b.id == id)
            .ok_or("调试板已移除")?;
        if boards.len() == 1 {
            return Err("配置至少保留一块调试板".into());
        }
        boards.remove(i);
    } else {
        let label = label.trim();
        if label.is_empty() || label.chars().count() > 64 {
            return Err("请输入 1～64 字的板子名称".into());
        }
        if boards.iter().any(|b| b.name == label) {
            return Err("此配置已有同名调试板".into());
        }
        boards.push(new_board(label.into()));
    }
    s.save(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serial::commands::SerialPortInfo;

    #[test]
    fn migrates_once_and_keeps_each_boards_serial_relay_and_grant_separate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.sqlite");
        let relay = |gpio, grant| json!({"controllerId":"hub","gpio":gpio,"activeHigh":true,"agentControl":grant});
        let make_serial = |port: &str| SerialIdentity {
            port: port.into(),
            ..Default::default()
        };
        let recipe = |name: &str| {
            json!({
                "name":name, "model":"RK3576", "kind":"openrockcli", "medium":"eMMC", "image":"test.img", "options":{}
            })
        };
        let legacy = json!({"recipes":{"RK":recipe("RK"),"Linux":recipe("Linux")},"power_control_enabled":true,"ports":{"P":{
            "physical":"usb-a","selected":"RK","routes":{"RK":"k","Linux":"k"},
            "enabled":true,"agentBind":false,"agentFlash":true,"serial":make_serial("COM7"),"power":relay(4,true)
        }}});
        {
            let station = Station::open(&path).unwrap();
            station
                .0
                .lock()
                .unwrap()
                .db
                .execute(
                    "INSERT OR REPLACE INTO settings VALUES(1,?)",
                    [legacy.to_string()],
                )
                .unwrap();
        }
        let station = Station::open(&path).unwrap();
        let mut s = station.0.lock().unwrap();
        let a = BoardTarget {
            product: "RK".into(),
            board: s.config.ports["P"].boards["RK"][0].id.clone(),
        };
        assert!(s.config.ports["P"].boards["Linux"][0].serial.is_none());
        assert!(s.config.ports["P"].boards["Linux"][0].power.is_none());
        edit_board(&mut s, "P", "usb-a", "RK", "板 B", None).unwrap();
        assert!(edit_board(&mut s, "P", "usb-a", "RK", "板 B", None).is_err());
        let b = BoardTarget {
            product: "RK".into(),
            board: s.config.ports["P"].boards["RK"][1].id.clone(),
        };
        let wrong = BoardTarget {
            product: "Linux".into(),
            board: b.board.clone(),
        };
        let com = |n: &str| SerialPortInfo {
            name: n.into(),
            vid: 0,
            pid: 0,
            serial_number: String::new(),
            interface_number: None,
            description: String::new(),
            manufacturer: String::new(),
        };
        let available = [com("COM7"), com("COM8")];
        let bind_serial = |s: &mut Inner, t: &BoardTarget, n: &str| {
            serial_binding::save_binding(
                s,
                "P",
                "usb-a",
                Some(t),
                None,
                Some(make_serial(n)),
                &available,
            )
        };
        assert!(bind_serial(&mut s, &wrong, "COM8").is_err());
        assert!(bind_serial(&mut s, &b, "COM7").is_err());
        bind_serial(&mut s, &b, "COM8").unwrap();
        let devices = [json!({"controllerId":"hub","index":0})];
        let bind_power = |s: &mut Inner, pin| {
            power::save_binding(
                s,
                "P",
                "usb-a",
                Some(&b),
                None,
                Some(serde_json::from_value(relay(pin, false)).unwrap()),
                &devices,
                Default::default(),
            )
        };
        assert!(bind_power(&mut s, 4).is_err());
        bind_power(&mut s, 5).unwrap();
        drop(s);
        drop(station);
        let reopened = Station::open(&path).unwrap();
        let mut s = reopened.0.lock().unwrap();
        select_port_recipe(&mut s, "P", "Linux").unwrap();
        let report = mcp::port_listing(&s, Some(&available));
        let p = &report["ports"]["P"];
        assert_eq!(p["boards"]["RK"][0]["serial"]["port"], "COM7");
        assert_eq!(p["boards"]["RK"][1]["serial"]["port"], "COM8");
        assert_eq!(p["boards"]["RK"][1]["power"]["gpio"], 5);
        assert!(p["serial"].is_null() && p["power"].is_null());
        assert!(power::authorized(&s, "P", None, true).is_err());
        assert!(power::authorized(&s, "P", Some(&a), true).is_ok());
        assert!(power::authorized(&s, "P", Some(&b), true).is_err());
        assert!(power::authorized(&s, "P", Some(&b), false).is_ok());
        edit_board(&mut s, "P", "usb-a", "RK", "", Some(&b.board)).unwrap();
        assert!(power::authorized(&s, "P", Some(&b), false).is_err());
        assert!(power::authorized(&s, "P", Some(&a), true).is_ok());
    }
}
