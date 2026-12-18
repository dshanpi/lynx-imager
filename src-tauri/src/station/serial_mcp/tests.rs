use super::*;

fn device(name: &str, channel: u8) -> SerialPortInfo {
    SerialPortInfo {
        name: name.into(),
        vid: 0x1a86,
        pid: 0x55d9,
        interface_number: Some(channel),
        serial_number: "test-quad-adapter".into(),
        description: "test".into(),
        manufacturer: String::new(),
    }
}

fn setup(path: &Path) -> (Station, Target) {
    let station = Station::open(path).unwrap();
    let target = Target {
        port: "A".into(),
        product: "test".into(),
        board: "first".into(),
    };
    let c: Config=serde_json::from_value(json!({
        "ports":{
            "A":{"physical":"socket-a","selected":"test","routes":{"test":"key-a"},
                "enabled":true,"agentBind":false,"agentFlash":false,"agentSerial":true,
                "boards":{"test":[{"id":"first","name":"A1","serial":identity(&device("COM14",3)),
                    "power":{"controllerId":"relay","gpio":4,"activeHigh":true,"agentControl":true}},
                    {"id":"second","name":"A1","serial":identity(&device("COM16",1))}]}},
            "B":{"physical":"socket-b","selected":"test","routes":{"test":"key-b"},
                "enabled":true,"agentBind":true,"agentFlash":true}
        },
        "recipes":{"test":{"name":"test","model":"RK3576","kind":"openrockcli","medium":"eMMC",
            "image":"fixture.img","options":{}}}
    })).unwrap();
    station.0.lock().unwrap().save(c).unwrap();
    (station, target)
}

fn request(s: &Inner, t: &Target, dev: &SerialPortInfo) -> Change {
    let view = query(s, t, std::slice::from_ref(dev), &[]).unwrap();
    assert!(!view.to_string().contains("test-quad-adapter"));
    serde_json::from_value(json!({"target":view["target"],"physical":view["physical"],
        "expectedBindingId":view["bindingId"],"serial":dev.name,"deviceId":view["candidates"][0]["deviceId"]})).unwrap()
}

fn apply(s: &mut Inner, r: &Change, devices: &[SerialPortInfo]) -> Result<Value, String> {
    change(s, r, devices, &[], &CancellationToken::new())
}

#[test]
fn dry_run_then_commit_only_changes_the_target_serial_and_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("station.sqlite");
    let (station, t) = setup(&path);
    let devices = [device("COM17", 0), device("COM16", 1)];
    let mut s = station.0.lock().unwrap();
    let mut expected = json!(s.config);
    let view = query(&s, &t, &devices, &[]).unwrap();
    assert_eq!(view["serial"], json!({"port":"COM14","status":"offline"}));
    assert_eq!(view["candidates"][1]["boundElsewhere"], true);
    let mut r = request(&s, &t, &devices[0]);
    r.check_only = true;
    let checked = apply(&mut s, &r, &devices).unwrap();
    assert_eq!(checked["wouldChange"], true);
    assert_eq!(checked["changed"], false);
    assert_eq!(checked["serial"], view["serial"]);
    assert_eq!(json!(s.config), expected);
    r.check_only = false;
    let saved = apply(&mut s, &r, &devices).unwrap();
    assert_eq!(saved["serial"], json!({"port":"COM17","status":"online"}));
    assert_eq!(saved["changed"], true);
    assert_ne!(saved["bindingId"], view["bindingId"]);
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_STALE"));
    r.expected_binding_id = saved["bindingId"].as_str().unwrap().into();
    assert_eq!(apply(&mut s, &r, &devices).unwrap()["changed"], false);
    expected["ports"]["A"]["boards"]["test"][0]["serial"] = json!(identity(&devices[0]));
    assert_eq!(json!(s.config), expected);
    drop(s);
    drop(station);
    let reopened = Station::open(&path).unwrap();
    let s = reopened.0.lock().unwrap();
    assert_eq!(
        mcp::port_listing(&s, Some(&devices))["ports"]["A"]["boards"]["test"][0]["serial"],
        saved["serial"]
    );
    assert_eq!(
        query(&s, &t, &devices, &[]).unwrap()["bindingId"],
        saved["bindingId"]
    );
}

#[test]
fn legacy_flash_and_route_grants_do_not_allow_serial_and_local_grant_can_be_revoked() {
    let (station, mut t) = setup(Path::new(":memory:"));
    let mut s = station.0.lock().unwrap();
    t.port = "B".into();
    t.board = s.config.ports["B"].boards["test"][0].id.clone();
    assert!(query(&s, &t, &[], &[])
        .unwrap_err()
        .starts_with("SERIAL_DENIED"));
    let setup = |grant| PortSetup {
        name: "B".into(),
        recipe: "test".into(),
        binding: "key-b".into(),
        enabled: true,
        agent_flash: true,
        agent_bind: true,
        agent_serial: grant,
        additional_recipes: Default::default(),
        create_only: false,
    };
    save_port(&mut s, setup(Some(true)), "socket-b".into()).unwrap();
    save_port(&mut s, setup(None), "socket-b".into()).unwrap();
    let devices = [device("COM17", 0)];
    let r = request(&s, &t, &devices[0]);
    assert!(query(&s, &t, &devices, &[]).unwrap()["serial"].is_null());
    save_port(&mut s, setup(Some(false)), "socket-b".into()).unwrap();
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_DENIED"));
    save_port(&mut s, setup(Some(true)), "socket-b".into()).unwrap();
    assert_eq!(apply(&mut s, &r, &devices).unwrap()["changed"], true);
    let p = &s.config.ports["B"];
    assert!(p.agent_flash && p.agent_bind && p.agent_serial);
}

#[test]
fn reject_changed_binding_device_target_or_profile_and_busy_resources() {
    let (station, t) = setup(Path::new(":memory:"));
    let mut s = station.0.lock().unwrap();
    let devices = [device("COM17", 0)];
    let mut r = request(&s, &t, &devices[0]);
    let before = json!(s.config);
    for (devices, code) in [
        (vec![], "SERIAL_OFFLINE"),
        (vec![device("COM17", 2)], "SERIAL_DEVICE_CHANGED"),
        (
            vec![device("COM17", 0), device("COM17", 1)],
            "SERIAL_AMBIGUOUS",
        ),
    ] {
        assert!(apply(&mut s, &r, &devices).unwrap_err().starts_with(code));
    }
    for name in ["COM14", "COM17"] {
        assert!(change(
            &mut s,
            &r,
            &devices,
            &[name.into()],
            &CancellationToken::new()
        )
        .unwrap_err()
        .starts_with("SERIAL_BUSY"));
    }
    let stop = CancellationToken::new();
    stop.cancel();
    assert!(change(&mut s, &r, &devices, &[], &stop)
        .unwrap_err()
        .starts_with("SERIAL_STOPPED"));
    s.busy.insert("A".into());
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_BUSY"));
    s.busy.clear();
    s.batch = Some(batch::Batch::new("mock".into(), "test".into(), 1));
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_BUSY"));
    s.batch = None;
    s.device_targets.insert("key-a".into(), "socket-a".into());
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_BUSY"));
    s.device_targets.clear();
    r.target.board = "second".into();
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_STALE"));
    r.target.board = "A1".into();
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_TARGET"));
    r.target = t.clone();
    r.physical = "socket-b".into();
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_STALE"));
    r.physical = "socket-a".into();
    assert_eq!(json!(s.config), before);
    s.config.ports.get_mut("A").unwrap().selected = "other".into();
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_TARGET"));
    let p = s.config.ports.get_mut("A").unwrap();
    p.selected = "test".into();
    p.board_mut("first")
        .unwrap()
        .serial
        .as_mut()
        .unwrap()
        .serial_number = "different".into();
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_STALE"));
}

#[test]
fn another_board_owns_the_port_or_the_renumbered_adapter_interface() {
    let (station, t) = setup(Path::new(":memory:"));
    let mut s = station.0.lock().unwrap();
    for dev in [device("COM16", 0), device("COM22", 1)] {
        let req = request(&s, &t, &dev);
        assert!(apply(&mut s, &req, &[dev])
            .unwrap_err()
            .starts_with("SERIAL_CONFLICT"));
    }
    let device = device("COM18", 2);
    let req = request(&s, &t, &device);
    let other = s.config.ports.get_mut("B").unwrap();
    other.enabled = false;
    other.boards.get_mut("test").unwrap()[0].serial = Some(identity(&device));
    assert!(apply(&mut s, &req, &[device])
        .unwrap_err()
        .starts_with("SERIAL_CONFLICT"));
}

#[test]
fn reject_grant_injection_missing_expected_and_failed_persistence() {
    let (station, t) = setup(Path::new(":memory:"));
    let mut s = station.0.lock().unwrap();
    let devices = [device("COM17", 0)];
    let r = request(&s, &t, &devices[0]);
    let mut args =
        json!({"target":t,"physical":r.physical,"serial":r.serial,"deviceId":r.device_id});
    assert!(serde_json::from_value::<Change>(args.clone()).is_err());
    args["expectedBindingId"] = json!(r.expected_binding_id);
    args["agentSerial"] = json!(true);
    assert!(serde_json::from_value::<Change>(args).is_err());
    let before = json!(s.config);
    s.db.execute_batch("PRAGMA query_only=ON").unwrap();
    assert!(apply(&mut s, &r, &devices)
        .unwrap_err()
        .starts_with("SERIAL_SAVE"));
    assert_eq!(json!(s.config), before);
}

#[cfg(windows)]
#[test]
fn separate_maintenance_instances_block_changes_until_exit() {
    let root = tempfile::tempdir().unwrap();
    let mut active = maintenance_guards(root.path(), "test").unwrap();
    active.remove(0);
    assert!(maintenance_guards(root.path(), "test")
        .unwrap_err()
        .starts_with("SERIAL_BUSY"));
    drop(active);
    assert!(maintenance_guards(root.path(), "test").is_ok());
}
