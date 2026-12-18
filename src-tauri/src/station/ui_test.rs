//! Dedicated Windows test executable. No single-instance plugin, normal startup,
//! device watchers, shell, arbitrary IPC, or network control server in this host.
use super::*;
use crate::hardware_safety::{self, HardwareSafetyState};
#[cfg(feature = "a1-remembered-upgrades")]
use crate::imager_emmc::partitions::mcp::authorization;
use crate::imager_emmc::partitions::mcp::linux_ro;
use rusqlite::OpenFlags;
use std::{
    io::{self, BufRead, Read, Write},
    os::windows::io::AsRawHandle,
    path::PathBuf,
    sync::mpsc,
    time::Duration,
};
use windows::Win32::{
    Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAGS, HANDLE_FLAG_INHERIT},
    Storage::FileSystem::{GetFileType, FILE_TYPE_PIPE},
};

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Ready,
    State,
    OpenMcp,
    StartMcp,
    StopMcp,
    Credentials,
    #[cfg(feature = "a1-early-consent")]
    RequestPreauthorization,
    Exit,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: u32,
    cmd: Action,
    #[cfg(feature = "a1-early-consent")]
    #[serde(default, skip_serializing)]
    session_id: Option<String>,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Page {
    Home,
    Mcp,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PortView {
    port: String,
    product: String,
    physical: String,
    enabled: bool,
    authorized: bool,
    busy: bool,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct View {
    page: Page,
    ready: bool,
    busy: bool,
    error: Option<String>,
    endpoint: Option<String>,
    lan: bool,
    ports: Vec<PortView>,
    task_status: Option<String>,
}

struct Bridge {
    next: tokio::sync::Mutex<tokio::sync::mpsc::Receiver<Request>>,
    replies: mpsc::SyncSender<(u32, View)>,
}
#[tauri::command]
async fn ui_test_next(app: AppHandle) -> Option<Request> {
    app.state::<Bridge>().next.lock().await.recv().await
}
#[tauri::command]
fn ui_test_report(bridge: tauri::State<'_, Bridge>, id: u32, view: View) -> Result<(), ()> {
    bridge.replies.try_send((id, view)).map_err(|_| ())
}

// Import only selected RK3576 eMMC routes into a fresh in-memory station. The
// caller cannot supply a configuration path, a new route, or a grant.
struct Profile(Option<PathBuf>);
fn saved(path: &Path) -> Result<(Config, BTreeSet<String>), String> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
    db.execute_batch("PRAGMA query_only=ON; BEGIN")
        .map_err(err)?;
    let data: String = db
        .query_row("SELECT data FROM settings WHERE id=1", [], |r| r.get(0))
        .map_err(err)?;
    let mut running = db
        .prepare("SELECT DISTINCT port FROM jobs WHERE finished IS NULL")
        .map_err(err)?;
    let busy = running
        .query_map([], |r| r.get(0))
        .map_err(err)?
        .collect::<rusqlite::Result<BTreeSet<String>>>()
        .map_err(err)?;
    Ok((serde_json::from_str(&data).map_err(err)?, busy))
}

fn project(source: &Config, busy: &BTreeSet<String>) -> Config {
    let mut out = Config::default();
    for (name, p) in &source.ports {
        let Some(recipe) = source
            .recipes
            .get(&p.selected)
            .filter(|r| mcp::is_a1_recipe(r) && r.name == p.selected)
        else {
            continue;
        };
        // Never import user flasher commands, image paths, power or serial bindings.
        out.recipes.insert(
            p.selected.clone(),
            Recipe {
                name: p.selected.clone(),
                model: recipe.model.clone(),
                chip_model: recipe.chip_model.clone(),
                kind: recipe.kind.clone(),
                medium: recipe.medium.clone(),
                image: String::new(),
                options: Value::Null,
                device_id: None,
                candidate_id: None,
            },
        );
        let mut port = Port {
            selected: p.selected.clone(),
            physical: p.physical.clone(),
            enabled: p.enabled,
            agent_flash: !busy.contains(name)
                && mcp::saved_grant(source, name, &p.selected).is_ok(),
            ..Port::default()
        };
        if let Some(key) = p.routes.get(&p.selected) {
            port.routes.insert(p.selected.clone(), key.clone());
        }
        out.ports.insert(name.clone(), port);
    }
    out
}
pub(super) fn check_grant(app: &AppHandle, grant: &mcp::PartitionGrant) -> Result<(), String> {
    let profile = app.state::<Profile>();
    let path = profile.0.as_deref().ok_or("空白测试实例未授权设备")?;
    let (source, busy) = saved(path).map_err(|_| "无法复核原端口授权")?;
    if busy.contains(&grant.port)
        || mcp::saved_grant(&source, &grant.port, &grant.product)? != *grant
    {
        return Err("原端口忙碌或授权已改变".into());
    }
    if linux_ro::active(app) {
        check_linux_route(&source, grant)?;
    }
    Ok(())
}

fn check_linux_route(source: &Config, grant: &mcp::PartitionGrant) -> Result<(), String> {
    let p = source.ports.get(&grant.port).ok_or("缺少原 A1 授权")?;
    let route = p.routes.get(&grant.product).ok_or("缺少原 A1 绑定")?;
    let path = p.physical.to_ascii_lowercase();
    let native = route.split_once(':').is_some_and(|(bus, tail)| {
        bus.parse::<u8>().is_ok()
            && (tail == "8" || format!("location:{}", tail.to_ascii_lowercase()) == path)
    });
    let usb8 =
        |p: &Port| topology::usb_chain(&p.physical.to_ascii_lowercase()).as_deref() == Some(&[8]);
    if !path.starts_with("location:pciroot(")
        || !usb8(p)
        || !native
        || source.ports.values().filter(|p| usb8(p)).count() != 1
    {
        return Err("LINUX_RO_BINDING · 需要唯一、已授权且路由一致的 A1 USB 8 绑定".into());
    }
    // The original R3 projection intentionally omits serial bindings. Check the
    // saved ones here without enumerating, acquiring or modifying any COM port.
    let mut assigned = p
        .serial
        .iter()
        .chain(
            p.boards
                .get(&grant.product)
                .into_iter()
                .flatten()
                .filter_map(|b| b.serial.as_ref()),
        )
        .peekable();
    if assigned.peek().is_some()
        && assigned
            .filter(|s| s.port.eq_ignore_ascii_case(linux_ro::SERIAL_PORT))
            .count()
            != 1
        || source.ports.iter().any(|(name, other)| {
            name != &grant.port
                && other
                    .serial
                    .iter()
                    .chain(
                        other
                            .boards
                            .values()
                            .flatten()
                            .filter_map(|b| b.serial.as_ref()),
                    )
                    .any(|s| s.port.eq_ignore_ascii_case(linux_ro::SERIAL_PORT))
        })
    {
        return Err(format!("LINUX_RO_SERIAL · 原调试串口绑定与 {} 配对冲突，请检查 USB 8 所选配置及其他端口的串口绑定",linux_ro::SERIAL_PORT));
    }
    Ok(())
}

fn private_stdio() -> bool {
    let handles = [io::stdin().as_raw_handle(), io::stdout().as_raw_handle()];
    handles.into_iter().all(|raw| unsafe {
        let h = HANDLE(raw);
        !h.is_invalid()
            && GetFileType(h) == FILE_TYPE_PIPE
            && SetHandleInformation(h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)).is_ok()
    })
}
fn send(out: &mut impl Write, value: Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, &value)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn reply(app: &AppHandle, req: Request, mut view: View) -> Value {
    let id = req.id;
    if view.lan {
        return json!({"id":id,"ok":false,"error":"LAN_FORBIDDEN"});
    }
    let active = !hardware_safety::active_reasons(app).is_empty();
    view.busy |= active;
    let mut result = json!({"id":id,"ok":view.error.is_none() && view.ready,"ui":view});
    if let Some(error) = &view.error {
        result["error"] = json!(error);
    }
    #[cfg(feature = "a1-early-consent")]
    if req.cmd == Action::RequestPreauthorization {
        // This creates a request for a human. There is no pipe action for a
        // decision, confirmation code, acknowledgement or consent preference.
        if view.ready
            && view.error.is_none()
            && view.page == Page::Mcp
            && linux_ro::is_ram(app)
            && lock(app).ok().is_some_and(|s| {
                s.server.as_ref().is_some_and(|server| {
                    server.lan_endpoint().is_none()
                        && view.endpoint.as_ref() == Some(&server.endpoint())
                })
            })
        {
            if let Some(session) = req.session_id {
                if let Ok(ticket) = crate::imager_emmc::partitions::mcp::request_preauthorization(
                    app.clone(),
                    session,
                ) {
                    result["ticket"] = ticket;
                    return result;
                }
            }
        }
        return json!({"id":id,"ok":false,"error":"A1_PAIRING_REQUIRED"});
    }
    if req.cmd == Action::Credentials {
        if view.ready && view.error.is_none() && view.page == Page::Mcp {
            if let Ok(s) = lock(app) {
                if let Some(server) = s.server.as_ref() {
                    let endpoint = server.endpoint();
                    if server.lan_endpoint().is_none() && view.endpoint.as_ref() == Some(&endpoint)
                    {
                        result["credentials"] = json!({"endpoint":endpoint,"token":server.token});
                        return result;
                    }
                }
            }
        }
        return json!({"id":id,"ok":false,"error":"MCP_NOT_READY"});
    }
    result
}
fn serve(
    app: &AppHandle,
    tx: tokio::sync::mpsc::Sender<Request>,
    replies: mpsc::Receiver<(u32, View)>,
) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    let mut previous = 0;
    loop {
        let mut line = Vec::new();
        if (&mut input).take(1025).read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.len() > 1024 || !line.ends_with(b"\n") {
            break;
        }
        let req = match serde_json::from_slice::<Request>(&line) {
            Ok(r) if r.id > previous => r,
            _ => {
                send(
                    &mut out,
                    json!({"id":0,"ok":false,"error":"INVALID_REQUEST"}),
                )?;
                continue;
            }
        };
        previous = req.id;
        #[cfg(feature = "a1-early-consent")]
        if (req.cmd == Action::RequestPreauthorization) != req.session_id.is_some() {
            send(
                &mut out,
                json!({"id":req.id,"ok":false,"error":"INVALID_REQUEST"}),
            )?;
            continue;
        }
        if matches!(req.cmd, Action::StopMcp | Action::Exit)
            && hardware_safety::activity_may_be_active_nonblocking(app)
        {
            send(&mut out, json!({"id":req.id,"ok":false,"error":"A1_BUSY"}))?;
            continue;
        }
        if req.cmd == Action::Exit {
            send(&mut out, json!({"id":req.id,"ok":true,"exiting":true}))?;
            break;
        }
        if tx.try_send(req.clone()).is_err() {
            break;
        }
        match replies.recv_timeout(Duration::from_secs(30)) {
            Ok((id, view)) if id == req.id => send(&mut out, reply(app, req, view))?,
            _ => {
                send(
                    &mut out,
                    json!({"id":req.id,"ok":false,"error":"FRONTEND_TIMEOUT"}),
                )?;
                break;
            }
        }
    }
    Ok(())
}

// Never add an approval action to Request. This IPC is only accepted from the
// foreground, visible embedded LYNX page in an explicit maintenance instance.
#[tauri::command]
fn imager_a1_mcp_decide(
    window: tauri::WebviewWindow,
    id: String,
    digest: String,
    confirmation: String,
    acknowledged: bool,
    remember: Option<bool>,
) -> Result<(), String> {
    if !cfg!(feature = "a1-ram-maintenance")
        || !linux_ro::is_ram(window.app_handle())
        || window.label() != "main"
        || !window.is_visible().unwrap_or(false)
        || window.is_minimized().unwrap_or(true)
        || !window.is_focused().unwrap_or(false)
    {
        return Err("请在本机 LYNX 确认窗口操作".into());
    }
    if remember == Some(true) {
        #[cfg(feature = "a1-remembered-upgrades")]
        return crate::imager_emmc::partitions::mcp::approve_remember(
            &id,
            &digest,
            &confirmation,
            acknowledged,
        );
        #[cfg(not(feature = "a1-remembered-upgrades"))]
        return Err("此版本不支持记住授权".into());
    }
    crate::imager_emmc::partitions::mcp::imager_a1_mcp_decide(
        id,
        digest,
        confirmation,
        acknowledged,
    )
}

fn embedded() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

fn run(use_saved: bool, ram: bool) -> anyhow::Result<i32> {
    let linux = linux_ro::Bridge::inherited(use_saved, ram)?;
    let mut context = embedded();
    let config = context.config_mut();
    // Windows drive-letter paths can deserialize as external URLs. Never
    // navigate to a dev server or accept a non-embedded frontend.
    anyhow::ensure!(
        !tauri::is_dev()
            && matches!(
                config.build.frontend_dist.as_ref(),
                Some(tauri::utils::config::FrontendDist::Directory(_))
            ),
        "embedded UI required"
    );
    let profile = Profile(if use_saved {
        Some(
            dirs::data_dir()
                .ok_or_else(|| anyhow::anyhow!("profile"))?
                .join(&config.identifier)
                .join("imager-station.sqlite"),
        )
    } else {
        None
    });
    #[cfg(feature = "a1-remembered-upgrades")]
    let suffix = if ram {
        authorization::SUFFIX
    } else {
        ".a1-ui-test-r5"
    };
    #[cfg(not(feature = "a1-remembered-upgrades"))]
    let suffix = if ram { ".a1-ram-r4" } else { ".a1-ui-test" };
    config.identifier.push_str(suffix);
    let _exclusive = if ram {
        let dir = dirs::data_local_dir()
            .ok_or_else(|| anyhow::anyhow!("local profile"))?
            .join(&config.identifier);
        #[cfg(feature = "a1-remembered-upgrades")]
        let lock = authorization::exclusive(&dir)?;
        #[cfg(not(feature = "a1-remembered-upgrades"))]
        let lock = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::create_dir_all(&dir)?;
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(dir.join("maintenance.lock"))?
        };
        Some(lock)
    } else {
        None
    };
    config.app.windows.clear();
    let station = Station::open(Path::new(":memory:")).map_err(anyhow::Error::msg)?;
    if let Some(path) = &profile.0 {
        let (source, busy) = saved(path).map_err(|_| anyhow::anyhow!("profile"))?;
        let mut s = station.0.lock().unwrap();
        s.config = project(&source, &busy);
        s.busy = busy
            .into_iter()
            .filter(|n| s.config.ports.contains_key(n))
            .collect();
    }
    let temp = tempfile::Builder::new().prefix("lynx-ui-r3-").tempdir()?;
    let web_data = temp.path().to_owned();
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    let (reports, replies) = mpsc::sync_channel(1);
    let app = tauri::Builder::default()
        .manage(linux)
        .manage(profile)
        .manage(station)
        .manage(HardwareSafetyState::default())
        .manage(Bridge {
            next: tokio::sync::Mutex::new(rx),
            replies: reports,
        })
        .invoke_handler(tauri::generate_handler![
            ui_test_next,
            ui_test_report,
            crate::station::station_state,
            crate::station::station_activity,
            crate::station::mcp::station_mcp,
            crate::imager_emmc::partitions::mcp::imager_a1_mcp_task,
            crate::imager_emmc::partitions::mcp::imager_a1_mcp_cancel,
            imager_a1_mcp_decide
        ])
        .on_window_event(move |_, event| {
            if ram {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    crate::imager_emmc::partitions::mcp::decline_pending();
                }
            }
        })
        .setup(move |app| {
            tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .visible(false)
            .title(if ram {
                "LYNX Imager · A1 RAM 分区维护"
            } else {
                "LYNX Imager · R3"
            })
            .focused(false)
            .skip_taskbar(true)
            .devtools(false)
            .inner_size(1280., 768.)
            .data_directory(web_data)
            .on_navigation(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.host_str() == Some("tauri.localhost")
                    && url.port().is_none()
            })
            .build()?;
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let _ = serve(&handle, tx, replies);
                let _ = tauri::async_runtime::block_on(mcp::station_mcp(handle.clone(), false, 0));
                handle.exit(0);
            });
            Ok(())
        })
        .build(context)?;
    let code = app.run_return(|_, _| {});
    // WebView2 can briefly keep its private profile open after the event loop.
    for _ in 0..40 {
        if std::fs::remove_dir_all(temp.path()).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(code)
}
pub fn run_ui_test() -> i32 {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(feature = "a1-remembered-upgrades")]
    if args.len() == 1
        && (args[0] == "--manage-a1-authorizations" || args[0] == "--a1-authorization-status")
    {
        let Some(base) = dirs::data_local_dir() else {
            return 70;
        };
        let home = base.join(format!(
            "{}{}",
            embedded().config().identifier,
            authorization::SUFFIX
        ));
        if args[0] == "--a1-authorization-status" {
            if !private_stdio() {
                return 64;
            }
            return if send(&mut io::stdout(), authorization::inventory(&home)).is_ok() {
                0
            } else {
                70
            };
        }
        return if authorization::manage(&home).is_ok() {
            0
        } else {
            70
        };
    }
    if args.len() != 1 || !private_stdio() {
        return 64;
    }
    let (use_saved, ram) = match args[0].to_str() {
        Some("--lynx-ui-test=empty") => (false, false),
        Some("--lynx-ui-test=authorized-a1") => (true, false),
        #[cfg(feature = "a1-ram-maintenance")]
        Some("--lynx-ui-test=authorized-ram") => (true, true),
        _ => return 64,
    };
    // Do not inherit an override of the private browser profile or remote debugging.
    for key in [
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "WEBVIEW2_USER_DATA_FOLDER",
        "WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER",
    ] {
        std::env::remove_var(key);
    }
    std::panic::set_hook(Box::new(|_| {}));
    run(use_saved, ram).unwrap_or_else(|_| {
        let _ = send(
            &mut io::stdout(),
            json!({"id":0,"ok":false,"error":"TEST_STARTUP_FAILED"}),
        );
        70
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_requires_unique_matching_usb8_and_no_serial_conflict() {
        let mut config = Config::default();
        let mut port = Port {
            physical: "location:pciroot(0)#pci(1400)#usbroot(0)#usb(8)".into(),
            enabled: true,
            agent_flash: true,
            selected: "A1".into(),
            routes: BTreeMap::from([(
                "A1".into(),
                "0:PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(8)".into(),
            )]),
            ..Port::default()
        };
        config.recipes.insert(
            "A1".into(),
            serde_json::from_value(json!({
                "name":"A1","model":"RK3576","kind":"openrockcli","medium":"eMMC",
                "image":"unused.img","options":null,"deviceId":null
            }))
            .unwrap(),
        );
        config.ports.insert("A".into(), port.clone());
        let grant = mcp::saved_grant(&config, "A", "A1").unwrap();
        assert!(check_linux_route(&config, &grant).is_ok());
        config.ports.insert("B".into(), port.clone());
        assert!(check_linux_route(&config, &grant).is_err());
        config.ports.remove("B");
        port.routes.insert("A1".into(), "2:9".into());
        config.ports.insert("A".into(), port.clone());
        assert!(check_linux_route(&config, &grant).is_err());
        port.routes.insert("A1".into(), "2:8".into());
        port.serial = Some(crate::serial::commands::SerialIdentity {
            port: "COM115".into(),
            vid: 1,
            pid: 1,
            serial_number: "test".into(),
            interface_number: None,
        });
        config.ports.insert("A".into(), port.clone());
        assert!(check_linux_route(&config, &grant).is_err());
        #[cfg(feature = "a1-com117")]
        {
            port.serial.as_mut().unwrap().port = "COM114".into();
            config.ports.insert("A".into(), port.clone());
            assert!(check_linux_route(&config, &grant)
                .unwrap_err()
                .contains("COM117"));
        }
        port.serial.as_mut().unwrap().port = linux_ro::SERIAL_PORT.into();
        config.ports.insert("A".into(), port);
        let grant = mcp::saved_grant(&config, "A", "A1").unwrap();
        assert!(check_linux_route(&config, &grant).is_ok());
    }

    #[test]
    fn only_selected_a1_routes_are_projected_and_no_grants_are_added() {
        let path = tempfile::tempdir().unwrap();
        let file = path.path().join("fixture.sqlite");
        let station = Station::open(&file).unwrap();
        let mut source = Config::default();
        source.power_control_enabled = true;
        source.mcp_lan_enabled = true;
        source.mcp_startup_port = std::num::NonZeroU16::new(8766);
        for (key, chip) in [("A1", "RK3576"), ("Other", "RK3568")] {
            source.recipes.insert(
                key.into(),
                serde_json::from_value(json!({
                    "name":key,"model":chip,"kind":"openrockcli","medium":"eMMC",
                    "image":"unused.img","options":{"custom":true},"deviceId":1
                }))
                .unwrap(),
            );
        }
        for (name, selected, grant) in [("A", "A1", true), ("B", "A1", false), ("C", "Other", true)]
        {
            source.ports.insert(
                name.into(),
                Port {
                    physical: format!("test-{name}"),
                    enabled: true,
                    agent_flash: grant,
                    agent_bind: true,
                    selected: selected.into(),
                    routes: BTreeMap::from([
                        ("A1".into(), name.into()),
                        ("Other".into(), name.into()),
                    ]),
                    ..Port::default()
                },
            );
        }
        station.0.lock().unwrap().save(source).unwrap();
        let before = std::fs::read(&file).unwrap();
        let (mut original, busy) = saved(&file).unwrap();
        let view = project(&original, &busy);
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert_eq!(view.ports.len(), 2);
        assert_eq!(view.recipes.len(), 1);
        assert!(
            !view.power_control_enabled && !view.mcp_lan_enabled && view.mcp_startup_port.is_none()
        );
        assert!(view.recipes["A1"].image.is_empty() && view.recipes["A1"].device_id.is_none());
        assert!(view.ports["A"].boards.is_empty() && !view.ports["A"].agent_bind);
        assert_eq!(view.ports["A"].routes.len(), 1);
        let grant = mcp::saved_grant(&view, "A", "A1").unwrap();
        assert_eq!(grant, mcp::saved_grant(&original, "A", "A1").unwrap());
        assert!(mcp::saved_grant(&view, "B", "A1").is_err());
        assert!(!project(&original, &BTreeSet::from(["A".into()])).ports["A"].agent_flash);
        original.ports.get_mut("A").unwrap().agent_flash = false;
        station.0.lock().unwrap().save(original).unwrap();
        assert!(mcp::saved_grant(&saved(&file).unwrap().0, "A", "A1").is_err());
    }

    #[test]
    #[cfg(feature = "a1-early-consent")]
    fn r6_pipe_can_request_review_but_cannot_send_consent() {
        let request = json!({"id":1,"cmd":"request_preauthorization","session_id":"a".repeat(32)});
        let req = serde_json::from_value::<Request>(request.clone()).unwrap();
        assert!(req.cmd == Action::RequestPreauthorization);
        assert!(json!(req).get("session_id").is_none());
        for key in [
            "remember",
            "approved",
            "confirmation",
            "acknowledged",
            "digest",
            "grant_id",
            "scope",
        ] {
            let mut forged = request.clone();
            forged[key] = json!(true);
            assert!(serde_json::from_value::<Request>(forged).is_err());
        }
    }

    #[test]
    fn pipe_commands_are_closed_and_do_not_accept_payloads() {
        for cmd in [
            "eval",
            "click",
            "shell",
            "set_port",
            "launch",
            "write",
            "power",
            "approve",
            "remember",
            "authorize",
            "revoke",
            "imager_a1_mcp_decide",
        ] {
            assert!(serde_json::from_value::<Request>(json!({"id":1,"cmd":cmd})).is_err());
        }
        assert!(
            serde_json::from_value::<Request>(json!({"id":1,"cmd":"start_mcp","lan":true}))
                .is_err()
        );
        assert!(
            serde_json::from_value::<View>(json!({"page":"mcp","ready":true,"busy":false,
            "lan":false,"ports":[],"token":"forbidden"}))
            .is_err()
        );
    }
}
