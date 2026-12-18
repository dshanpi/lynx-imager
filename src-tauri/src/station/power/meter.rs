use super::*;
use crate::hardware_monitor::ChannelSnapshot;

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Query {
    /// Exact port key from lynx_ports. Omit all fields to query all permitted boards.
    port: Option<String>,
    /// Currently selected configuration of this port.
    product: Option<String>,
    /// Board id from ports[port].boards[product]. Requires both port and product.
    board: Option<String>,
}

#[derive(Clone, PartialEq)]
struct Target {
    port: String,
    product: String,
    board: String,
    name: String,
    binding: PowerBinding,
}
type Groups = BTreeMap<String, Vec<Target>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PowerSample {
    board: String,
    controller_id: String,
    gpio: u8,
    sample: Option<ChannelSnapshot>,
    error: Option<String>,
    #[serde(skip)]
    port: String,
    #[serde(skip)]
    product: String,
    #[serde(skip)]
    name: String,
    #[serde(skip)]
    measured_at_ms: u64,
}

// None is the local webview. Even an empty MCP request must use Some.
fn targets(s: &Inner, query: Option<&Query>) -> Result<Groups, String> {
    require_enabled(s)?;
    if let Some(q) = query {
        if (q.product.is_some() && q.port.is_none()) || (q.board.is_some() && q.product.is_none()) {
            return Err("POWER_TARGET · 指定板子需要 port、product 和 board".into());
        }
        if let Some(name) = &q.port {
            let p = port_for_change(s, name)?;
            if !p.enabled || q.product.as_ref().is_some_and(|v| v != &p.selected) {
                return Err("POWER_TARGET · 请核对端口状态和当前烧录配置".into());
            }
        }
    }
    let mut groups = Groups::new();
    for (name, port) in &s.config.ports {
        if !port.enabled
            || s.busy.contains(name)
            || s.reserved(name)
            || query
                .and_then(|q| q.port.as_ref())
                .is_some_and(|n| n != name)
        {
            continue;
        }
        for board in port.boards.get(&port.selected).into_iter().flatten() {
            if let Some(q) = query {
                if !board.can_read_power()
                    || board.id.is_empty()
                    || q.board.as_ref().is_some_and(|id| id != &board.id)
                {
                    continue;
                }
            }
            if let Some(binding) = &board.power {
                if !binding.controller_id.trim().is_empty() && (4..=7).contains(&binding.gpio) {
                    groups
                        .entry(binding.controller_id.clone())
                        .or_default()
                        .push(Target {
                            port: name.clone(),
                            product: port.selected.clone(),
                            board: board.id.clone(),
                            name: board.name.clone(),
                            binding: binding.clone(),
                        });
                }
            }
        }
    }
    if query.is_some_and(|q| q.port.is_some()) && groups.is_empty() {
        return Err("POWER_NOT_GRANTED · 未匹配到已绑定且授权读取的调试板".into());
    }
    if query.is_some_and(|q| q.board.is_some()) && groups.values().map(Vec::len).sum::<usize>() != 1
    {
        return Err("POWER_TARGET · 调试板 ID 不唯一".into());
    }
    Ok(groups)
}

fn collect(
    groups: &Groups,
    devices: &[Value],
    mut read: impl FnMut(u32, &str, &[u8]) -> Result<Vec<ChannelSnapshot>, String>,
) -> Vec<PowerSample> {
    let mut output = Vec::new();
    for (controller, boards) in groups {
        let gpios: BTreeSet<_> = boards.iter().map(|b| b.binding.gpio).collect();
        let pins: Vec<_> = gpios.into_iter().collect();
        let Some(first) = boards.first() else {
            continue;
        };
        let result = first
            .binding
            .resolve(devices)
            .and_then(|index| read(index, controller, &pins));
        let measured_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        for target in boards {
            let binding = &target.binding;
            let sample = result.as_ref().ok().and_then(|channels| {
                channels
                    .iter()
                    .find(|v| v.relay_gpio == binding.gpio)
                    .cloned()
            });
            output.push(PowerSample {
                board: target.board.clone(),
                port: target.port.clone(),
                product: target.product.clone(),
                name: target.name.clone(),
                controller_id: controller.clone(),
                gpio: binding.gpio,
                sample,
                error: result.as_ref().err().cloned(),
                measured_at_ms,
            });
        }
    }
    output
}

fn agent_report(samples: &[PowerSample]) -> Value {
    let readings: Vec<_> = samples
        .iter()
        .map(|row| {
            let channel = row.sample.as_ref();
            let ok = channel.filter(|c| {
                c.status == "ok"
                    && c.current_a.is_some()
                    && c.bus_voltage_v.is_some()
                    && c.power_w.is_some()
            });
            let code = if ok.is_some() {
                None
            } else {
                Some(
                    channel
                        .and_then(|c| c.error_code.as_deref())
                        .unwrap_or("POWER_CONTROLLER_UNAVAILABLE"),
                )
            };
            json!({
                "port":row.port, "product":row.product, "board":row.board, "name":row.name,
                "gpio":row.gpio, "sampledAtMs":row.measured_at_ms,
                "status":if ok.is_some() {"ok"} else {"error"}, "errorCode":code,
                "currentMa":ok.and_then(|c| c.current_a).map(|a|a*1000.0),
                "voltageV":ok.and_then(|c| c.bus_voltage_v), "powerW":ok.and_then(|c| c.power_w)
            })
        })
        .collect();
    json!({"readings":readings})
}

fn check_session(session: Option<&CancellationToken>) -> Result<(), String> {
    if session.is_some_and(CancellationToken::is_cancelled) {
        return Err("MCP 连接已关闭".into());
    }
    Ok(())
}

/// Disabling power control takes the same activity lock and waits for release.
fn sample(
    app: &AppHandle,
    agent: Option<(&Query, &CancellationToken)>,
) -> Result<Vec<PowerSample>, String> {
    if crate::imager_emmc::A1_READ_ONLY_BUILD {
        return Err("此联调版本不支持电流检测".to_owned());
    }
    let station = state(app);
    let token = agent.map(|(_, token)| token);
    let query = agent.map(|(query, _)| query);
    check_session(token)?;
    // A one-shot MCP query may wait for a UI sample. A UI timer never queues up.
    let _activity = if agent.is_some() {
        station.2.lock().map_err(err)?
    } else {
        station.2.try_lock().map_err(|_| "电源控制器忙")?
    };
    check_session(token)?;
    let groups = targets(&*station.0.lock().map_err(err)?, query)?;
    if groups.is_empty() {
        return Ok(Vec::new());
    }
    if hardware_safety::activity_may_be_active_nonblocking(app) {
        return Err("硬件任务进行中，检测已暂停".to_owned());
    }
    let safety = app.state::<hardware_safety::HardwareSafetyState>();
    let _guard = safety.try_begin("LYNX Power", "电流检测", "CH347F")?;
    app.state::<Arc<HardwareMonitorState>>()
        .wait_until_released(Duration::ZERO)?;
    crate::flash_owner::check_ch347()?;
    let hw = app.state::<Arc<ch347::Ch347State>>();
    check_session(token)?;
    let devices = ch347::commands::list_devices_core(&hw);
    let recheck = || -> Result<(), String> {
        check_session(token)?;
        if agent.is_some() && targets(&*lock(app)?, query)? != groups {
            return Err("POWER_TARGET_CHANGED · 端口或授权已改变，请重新查询".into());
        }
        Ok(())
    };
    let samples = collect(&groups, &devices, |index, id, gpios| {
        recheck()?;
        ch347::commands::read_bound_power(&hw, index, id, gpios)
    });
    recheck()?;
    Ok(samples)
}

#[tauri::command]
pub(crate) async fn station_power_samples(app: AppHandle) -> Result<Vec<PowerSample>, String> {
    tauri::async_runtime::spawn_blocking(move || sample(&app, None))
        .await
        .map_err(err)?
}

pub(crate) async fn read(
    app: AppHandle,
    query: Query,
    session: CancellationToken,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let samples = sample(&app, Some((&query, &session)))?;
        let report = agent_report(&samples);
        check_session(Some(&session))?;
        Ok(report.to_string())
    })
    .await
    .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Port {
        let board = |id: &str, gpio: u8, control: bool| {
            json!({
                "id":id,"name":format!("Board {id}"),
                "power":{"controllerId":"box","gpio":gpio,"activeHigh":true,"agentControl":control}
            })
        };
        serde_json::from_value(json!({
            "enabled":true,"physical":"usb","selected":"A","routes":{"A":"usb","B":"usb"},
            "agentFlash":true,"agentBind":true,"agentSerial":true,
            "boards":{"A":[board("main",7,true),board("spare",4,false),board("local",5,false)],
                      "B":[board("inactive",6,true)]}
        }))
        .unwrap()
    }

    #[test]
    fn read_only_persists_without_control_and_cannot_follow_an_unbind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.sqlite");
        let target = debug_boards::BoardTarget {
            product: "A".into(),
            board: "spare".into(),
        };
        {
            let station = Station::open(&path).unwrap();
            let mut s = station.0.lock().unwrap();
            s.config.ports.insert("P".into(), fixture());
            s.config.power_control_enabled = true;
            let b = authorized(&s, "P", Some(&target), false).unwrap().clone();
            save_binding(
                &mut s,
                "P",
                "usb",
                Some(&target),
                Some(&b),
                Some(b.clone()),
                &[],
                ReadOnlyChange {
                    expected: false,
                    enabled: true,
                },
            )
            .unwrap();
        }
        let station = Station::open(&path).unwrap();
        let mut s = station.0.lock().unwrap();
        let report = mcp::port_listing(&s, None);
        let boards = &report["ports"]["P"]["boards"]["A"];
        assert_eq!(boards[0]["agentPowerRead"], true);
        assert_eq!(boards[1]["agentPowerRead"], true);
        assert_eq!(boards[1]["power"]["agentControl"], false);
        assert_eq!(boards[2]["agentPowerRead"], false);
        assert!(authorized(&s, "P", Some(&target), true).is_err());
        let q = Query {
            port: Some("P".into()),
            product: Some("A".into()),
            board: Some("spare".into()),
        };
        assert_eq!(targets(&s, Some(&q)).unwrap()["box"].len(), 1);
        let b = authorized(&s, "P", Some(&target), false).unwrap().clone();
        assert!(save_binding(
            &mut s,
            "P",
            "usb",
            Some(&target),
            Some(&b),
            None,
            &[],
            Default::default()
        )
        .is_err());
        save_binding(
            &mut s,
            "P",
            "usb",
            Some(&target),
            Some(&b),
            None,
            &[],
            ReadOnlyChange {
                expected: true,
                enabled: false,
            },
        )
        .unwrap();
        assert!(targets(&s, Some(&q)).is_err());
        assert!(
            !s.config.ports["P"]
                .target_board(Some(&target))
                .unwrap()
                .agent_power_read_only
        );
    }

    #[test]
    fn mcp_reads_fresh_values_for_only_granted_channels_and_never_substitutes_zero() {
        let dir = tempfile::tempdir().unwrap();
        let station = Station::open(&dir.path().join("station.sqlite")).unwrap();
        let mut s = station.0.lock().unwrap();
        let mut p = fixture();
        p.board_mut("spare").unwrap().agent_power_read_only = true;
        s.config.ports.insert("P".into(), p);
        let all = Query::default();
        assert!(targets(&s, Some(&all)).is_err());
        s.config.power_control_enabled = true;
        let devices = [json!({"controllerId":"box","index":2})];
        let mut calls = 0;
        let mut poll = |raw: i16| {
            let groups = targets(&s, Some(&all)).unwrap();
            let samples = collect(&groups, &devices, |index, id, pins| {
                calls += 1;
                assert_eq!((index, id, pins), (2, "box", &[4, 7][..]));
                crate::hardware_monitor::read_power_channels(pins, |address, reg| {
                    if address == 0x40 {
                        return Err("CH347_I2C_FAILED".into());
                    }
                    assert_eq!(address, 0x43);
                    let value: u16 = match reg {
                        0xfe => 0x5449,
                        0xff => 0x2261,
                        0 => 0x4127,
                        2 => 4000,
                        1 => raw as u16,
                        _ => unreachable!(),
                    };
                    Ok(value.to_be_bytes())
                })
            });
            agent_report(&samples)
        };
        let report = poll(600);
        let rows = report["readings"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["port"], "P");
        assert_eq!(rows[0]["product"], "A");
        assert_eq!(rows[0]["board"], "main");
        assert_eq!(rows[0]["gpio"], 7);
        assert_eq!(rows[0]["status"], "ok");
        assert!(rows[0]["sampledAtMs"].as_u64().unwrap() > 0);
        assert!((rows[0]["currentMa"].as_f64().unwrap() - 100.).abs() < 1e-8);
        assert_eq!(rows[0]["voltageV"], 5.0);
        assert!((rows[0]["powerW"].as_f64().unwrap() - 0.5).abs() < 1e-8);
        assert!(rows[0].get("controllerId").is_none());
        assert_eq!(rows[1]["board"], "spare");
        assert_eq!(rows[1]["status"], "error");
        assert_eq!(rows[1]["errorCode"], "CH347_I2C_FAILED");
        for field in ["voltageV", "currentMa", "powerW"] {
            assert!(rows[1][field].is_null());
        }
        assert_eq!(poll(0)["readings"][0]["currentMa"], 0.0);
        assert!(poll(-1200)["readings"][0]["currentMa"].as_f64().unwrap() < 0.);
        assert_eq!(calls, 3);
    }

    #[test]
    fn mcp_rejects_wrong_scope_and_skips_busy_and_disabled_ports() {
        let dir = tempfile::tempdir().unwrap();
        let station = Station::open(&dir.path().join("station.sqlite")).unwrap();
        let mut s = station.0.lock().unwrap();
        s.config.power_control_enabled = true;
        s.config.ports.insert("P".into(), fixture());
        let filter =
            |s: &Inner, value: Value| targets(s, Some(&serde_json::from_value(value).unwrap()));
        for invalid in [
            json!({"board":"main"}),
            json!({"product":"A"}),
            json!({"port":"wrong"}),
            json!({"port":"P","board":"main"}),
            json!({"port":"P","product":"A","board":"local"}),
            json!({"port":"P","product":"B","board":"inactive"}),
        ] {
            assert!(filter(&s, invalid).is_err());
        }
        assert_eq!(filter(&s, json!({"port":"P"})).unwrap()["box"].len(), 1);
        s.busy.insert("P".into());
        assert!(filter(&s, json!({"port":"P"})).is_err());
        assert!(filter(&s, json!({})).unwrap().is_empty());
        s.busy.clear();
        s.config.ports.get_mut("P").unwrap().enabled = false;
        assert!(filter(&s, json!({})).unwrap().is_empty());
        let session = CancellationToken::new();
        session.cancel();
        assert!(check_session(Some(&session)).is_err());
    }

    #[test]
    fn polling_respects_switch_selected_product_busy_and_ambiguous_controllers() {
        let dir = tempfile::tempdir().unwrap();
        let station = Station::open(&dir.path().join("station.sqlite")).unwrap();
        let mut s = station.0.lock().unwrap();
        let board = |id: &str, controller: &str, gpio: u8| {
            json!({
                "id":id,"name":id,"power":{"controllerId":controller,"gpio":gpio,"activeHigh":true}
            })
        };
        let port = json!({
            "enabled":true, "physical":"usb", "selected":"A", "routes":{},
            "agentFlash":false, "agentBind":false,
            "boards":{"A":[board("first","one",6),board("second","one",4),board("third","two",5)],
                      "B":[board("hidden","one",7)]}
        });
        s.config
            .ports
            .insert("fixture".into(), serde_json::from_value(port).unwrap());
        assert!(targets(&s, None).is_err());
        s.config.power_control_enabled = true;
        s.busy.insert("fixture".into());
        assert!(targets(&s, None).unwrap().is_empty());
        s.busy.clear();
        let devices = [
            json!({"controllerId":"one","index":2}),
            json!({"controllerId":"two","index":3}),
            json!({"controllerId":"two","index":4}),
        ];
        let mut count = 0;
        let results = collect(&targets(&s, None).unwrap(), &devices, |index, id, pins| {
            count += 1;
            assert_eq!((index, id, pins), (2, "one", &[4, 6][..]));
            crate::hardware_monitor::read_power_channels(
                pins,
                |_, _| Err("CH347_I2C_FAILED".into()),
            )
        });
        assert_eq!(count, 1);
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].board, "first");
        assert_eq!(results[0].sample.as_ref().unwrap().relay_gpio, 6);
        assert_eq!(results[1].sample.as_ref().unwrap().address, 0x40);
        assert!(results[2].error.as_ref().unwrap().contains("重复"));
        s.config.ports.get_mut("fixture").unwrap().enabled = false;
        assert!(targets(&s, None).unwrap().is_empty());
    }
}
