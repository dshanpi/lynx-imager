use super::*;
use axum::{
    extract::{ConnectInfo, Request},
    http::{header::AUTHORIZATION, StatusCode},
    middleware,
    middleware::Next,
    Router,
};
use rmcp::{
    handler::server::{tool::ToolRouter, wrapper::Parameters},
    model::{ServerCapabilities, ServerInfo},
    schemars, tool, tool_handler, tool_router,
    transport::{
        streamable_http_server::{
            session::local::LocalSessionManager, tower::StreamableHttpService,
        },
        StreamableHttpServerConfig,
    },
    ServerHandler,
};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    num::NonZeroU16,
    time::Duration,
};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
struct FlashMcp {
    app: AppHandle,
    lifetime: CancellationToken,
    tool_router: ToolRouter<Self>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct Binding {
    port: String,
    product: String,
    enabled: bool,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct Flash {
    port: Option<String>,
    product: Option<String>,
    target: Option<devices::LiveTarget>,
    #[serde(default)]
    image: Option<String>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct Status {
    id: String,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct Scan {
    port: Option<String>,
    product: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct PortPower {
    port: String,
    product: Option<String>,
    board: Option<String>,
    action: power::Action,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
enum BootPlatform {
    Rockchip,
    Allwinner,
    Nxp,
    St,
    Kendryte,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct BootModeGuide {
    /// Omit for the workflow. Select rockchip for RK chips, allwinner for T113/V861,
    /// nxp for i.MX, st for STM32MP1, or kendryte for K230.
    platform: Option<BootPlatform>,
}

#[tool_router]
impl FlashMcp {
    #[tool(
        name = "lynx_boot_mode_guide",
        description = "Read the LYNX skill for entering a board's USB download mode from UART or physical boot controls. Omit platform for the overview. This tool only returns instructions.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn boot_mode_guide(
        &self,
        Parameters(req): Parameters<BootModeGuide>,
    ) -> Result<String, String> {
        let path = req.platform.map(|platform| match platform {
            BootPlatform::Rockchip => "references/rockchip.md",
            BootPlatform::Allwinner => "references/allwinner.md",
            BootPlatform::Nxp => "references/nxp.md",
            BootPlatform::St => "references/st.md",
            BootPlatform::Kendryte => "references/kendryte.md",
        });
        crate::skills::read(
            crate::skills::SkillDomain::Linux,
            crate::skills::SkillReadRequest {
                name: crate::skills::BOOT_MODE_SKILL.into(),
                relative_path: path.map(str::to_owned),
                offset: None,
                max_bytes: None,
            },
        )
    }

    #[tool(
        name = "lynx_ports",
        description = "Read ports[port].boards[product] to find each board id, serial status and power channel. serial and power are null when unbound. lynx_power requires powerControlEnabled and the individual power.agentControl grant. Power bindings do not measure board supply voltage."
    )]
    async fn ports(&self) -> Result<String, String> {
        let app = self.app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let has_serial = lock(&app)?
                .config
                .ports
                .values()
                .any(|p| p.boards.values().flatten().any(|b| b.serial.is_some()));
            let available = if has_serial {
                crate::serial::commands::serial_list_ports(app.clone()).ok()
            } else {
                None
            };
            Ok(port_listing(&*lock(&app)?, available.as_deref()).to_string())
        })
        .await
        .map_err(err)?
    }
    #[tool(
        name = "lynx_detect",
        description = "Pass product (name from lynx_ports.products) to list online USB download devices. Choose one returned target for lynx_flash. modelVerified indicates a reported chip match. Alternatively pass port to check a fixed wiring."
    )]
    async fn detect(&self, Parameters(req): Parameters<Scan>) -> Result<String, String> {
        let port = match (req.product, req.port) {
            (Some(product), None) => {
                let devices = devices::station_device_scan(self.app.clone(), product.clone()).await?;
                return Ok(json!({"product":product,"devices":devices}).to_string());
            }
            (None, Some(port)) => port,
            _ => return Err("请选择一个 product 或 port".into()),
        };
        let (product, binding, physical) = {
            let s = lock(&self.app)?;
            let p = s.config.ports.get(&port).ok_or("未知端口")?;
            (
                p.selected.clone(),
                p.routes.get(&p.selected).cloned().ok_or("未绑定")?,
                p.physical.clone(),
            )
        };
        let found = station_scan(self.app.clone(), product).await?;
        Ok(
            json!({"binding":binding,"matches":found.iter().filter(|v|v.key==binding && v.physical==physical).count()})
                .to_string(),
        )
    }
    #[tool(
        name = "lynx_power",
        description = "Switch one board's power channel. Use lynx_ports to look up the port, product and board ID. The port must be enabled and that board's power binding must grant agentControl. A port alone is accepted only for a single board. Success acknowledges the GPIO command.",
        annotations(read_only_hint = false, destructive_hint = true)
    )]
    async fn power(&self, Parameters(req): Parameters<PortPower>) -> Result<String, String> {
        let target = match (req.product, req.board) {
            (Some(product), Some(board)) => Some(debug_boards::BoardTarget { product, board }),
            (None, None) => None,
            _ => return Err("请同时指定 product 和 board".into()),
        };
        power::operate(
            self.app.clone(),
            req.port.clone(),
            req.action,
            target,
            None,
            Some(self.lifetime.clone()),
        )
        .await?;
        Ok(json!({"port":req.port, "commanded":req.action}).to_string())
    }
    #[tool(
        name = "lynx_bind",
        description = "Select or disable a locally approved product from the port's routes. Requires agentBind. Products under pendingProducts must first be approved in Port Management."
    )]
    async fn bind(&self, Parameters(req): Parameters<Binding>) -> Result<String, String> {
        if self.lifetime.is_cancelled() {
            return Err("MCP 连接已关闭".into());
        }
        rebind(&self.app, &req.port, &req.product, req.enabled)?;
        Ok("ok".into())
    }
    #[tool(
        name = "lynx_flash",
        description = "Flash a shared product with deviceFlashGranted using its saved image and the exact target chosen from lynx_detect(product). Requires modelVerified. Alternatively pass an explicitly authorized fixed port and optional image. Returns job ID for lynx_job."
    )]
    async fn flash(&self, Parameters(req): Parameters<Flash>) -> Result<String, String> {
        if self.lifetime.is_cancelled() {
            return Err("MCP 连接已关闭".into());
        }
        let label = req.port.as_ref().or(req.product.as_ref()).cloned().unwrap_or_default();
        let result = match (req.product, req.target, req.port) {
            (Some(product), Some(target), None) => {
                let recipe = lock(&self.app)?.config.recipes.get(&product).cloned().ok_or("未知配置")?;
                execute::submit_device(&self.app, recipe, target, req.image, "agent", Some(&self.lifetime)).await
            }
            (None, None, Some(port)) => execute::submit(&self.app, &port, req.image, "agent", None),
            _ => Err("请选择 product 和本次在线设备 target，或指定固定接线 port".into()),
        };
        if let Err(reason) = &result {
            let mut s = lock(&self.app)?;
            if !self.lifetime.is_cancelled() {
                s.last_rejection = Some(
                    json!({"port":label.chars().take(100).collect::<String>(),
                    "reason":reason,"at":now_seconds()}),
                );
                drop(s);
                activity_changed(&self.app);
            }
        }
        result
    }
    #[tool(
        name = "lynx_job",
        description = "Read one submitted flash job including the port, product, actual image digest and final outcome."
    )]
    async fn job(&self, Parameters(req): Parameters<Status>) -> Result<String, String> {
        let rows = station_jobs(
            self.app.clone(),
            Filter {
                id: Some(req.id),
                ..Default::default()
            },
        )?;
        rows.first()
            .map(Value::to_string)
            .ok_or_else(|| "未知任务".into())
    }
}
fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn port_listing(
    s: &Inner,
    available: Option<&[crate::serial::commands::SerialPortInfo]>,
) -> Value {
    let ports = s.config.ports.iter().map(|(name, p)| {
        let boards: BTreeMap<_, _> = p.boards.iter().map(|(product, group)| {
            (product, group.iter().map(|b| json!({
                "id":b.id, "name":b.name, "power":b.power,
                "serial":b.serial.as_ref().map(|s| serial_binding::report(s, available))
            })).collect::<Vec<_>>())
        }).collect();
        let single = p.target_board(None).ok();
        (name, json!({
            "model": s.config.recipes.get(&p.selected).map(|r| &r.model),
            "physical": p.physical, "routes": p.routes, "selected": p.selected,
            "pendingProducts": p.observed_routes.keys().collect::<Vec<_>>(),
            "enabled": p.enabled, "agentFlash": p.agent_flash, "agentBind": p.agent_bind,
            "boards": boards,
            "power": single.and_then(|b| b.power.as_ref()),
            "serial": single.and_then(|b| b.serial.as_ref()).map(|serial| serial_binding::report(serial, available))
        }))
    }).collect::<BTreeMap<_, _>>();
    json!({"ports":ports,"powerControlEnabled":s.config.power_control_enabled,"busy":s.busy,"batch":s.batch,"products":s.config.recipes.values().map(|r|json!({"name":r.name,"model":r.model,"medium":r.medium,"backend":r.kind,"deviceFlashGranted":s.config.device_flash_grants.contains(&r.name)})).collect::<Vec<_>>()})
}

#[tool_handler(router=self.tool_router)]
impl ServerHandler for FlashMcp {
    async fn on_initialized(&self, context: rmcp::service::NotificationContext<rmcp::RoleServer>) {
        if let Some(peer) = context.peer.peer_info() {
            if let Ok(mut s) = lock(&self.app) {
                if !self.lifetime.is_cancelled() {
                    s.last_client = Some(
                        json!({"name": peer.client_info.name.chars().take(100).collect::<String>(), "at":now_seconds()}),
                    );
                    drop(s);
                    activity_changed(&self.app);
                }
            }
        }
    }
    fn get_info(&self) -> ServerInfo {
        let mut info = ServerInfo::default();
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info.instructions=Some("LYNX Imager. Use lynx_ports and lynx_detect to verify the requested port. If it is not in USB download mode, read lynx_boot_mode_guide for the chip vendor and verify detection again before flashing. Poll each returned job ID. Only operators can grant permissions.".into());
        info
    }
}
struct Listener {
    address: SocketAddr,
    cancel: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl Listener {
    async fn stop(mut self) {
        self.cancel.cancel();
        if tokio::time::timeout(Duration::from_secs(2), &mut self.task)
            .await
            .is_err()
        {
            self.task.abort();
            let _ = self.task.await;
        }
    }
}

pub(super) struct Server {
    local: Listener,
    lan: Option<Listener>,
    pub(super) token: String,
    pub(super) lan_error: Option<String>,
}

impl Server {
    pub(super) fn endpoint(&self) -> String {
        format!("http://{}/mcp", self.local.address)
    }

    pub(super) fn lan_endpoint(&self) -> Option<String> {
        self.lan
            .as_ref()
            .map(|listener| format!("http://{}/mcp", listener.address))
    }
}

#[derive(Clone, Copy)]
struct LanNetwork {
    ip: Ipv4Addr,
    netmask: Ipv4Addr,
}

impl LanNetwork {
    fn allows(self, peer: IpAddr) -> bool {
        let IpAddr::V4(peer) = peer else { return false };
        let mask = u32::from(self.netmask);
        mask != 0
            && (peer.is_private() || peer.is_link_local())
            && (u32::from(peer) & mask) == (u32::from(self.ip) & mask)
    }
}

fn lan_network() -> Result<LanNetwork, String> {
    let preferred = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|socket| {
            // UDP connect selects the system's preferred interface without sending packets.
            socket.connect("8.8.8.8:80")?;
            socket.local_addr()
        })
        .ok()
        .map(|addr| addr.ip());
    if_addrs::get_if_addrs()
        .map_err(|e| format!("无法读取本机网卡：{e}"))?
        .into_iter()
        .filter(|iface| iface.is_oper_up() && !iface.is_p2p())
        .filter_map(|iface| match iface.addr {
            if_addrs::IfAddr::V4(v4)
                if (v4.ip.is_private() || v4.ip.is_link_local())
                    && !v4.netmask.is_unspecified() =>
            {
                Some(LanNetwork {
                    ip: v4.ip,
                    netmask: v4.netmask,
                })
            }
            _ => None,
        })
        .min_by_key(|net| {
            (
                preferred != Some(net.ip.into()),
                net.ip.is_link_local(),
                net.ip,
            )
        })
        .ok_or_else(|| "未找到可用的局域网 IPv4 地址，请连接网络后重试。".into())
}

async fn bind_lan(port: u16) -> Result<(TcpListener, LanNetwork), String> {
    let network = lan_network()?;
    let listener = TcpListener::bind((network.ip, port))
        .await
        .map_err(|e| format!("无法监听局域网地址 {}:{port}：{e}", network.ip))?;
    Ok((listener, network))
}

fn serve(
    app: &AppHandle,
    listener: TcpListener,
    token: &str,
    lan: Option<LanNetwork>,
) -> Result<Listener, String> {
    let address = listener.local_addr().map_err(err)?;
    let cancel = CancellationToken::new();
    let ctx = app.clone();
    let lifetime = cancel.clone();
    let request_lifetime = cancel.clone();
    let shutdown = cancel.clone();
    let bearer = format!("Bearer {token}");
    let origins = match lan {
        Some(_) => vec![format!("http://{address}")],
        None => vec![
            format!("http://{address}"),
            format!("http://localhost:{}", address.port()),
        ],
    };
    let allowed_hosts = match lan {
        Some(_) => vec![address.to_string()],
        None => vec![address.to_string(), format!("localhost:{}", address.port())],
    };
    let service: StreamableHttpService<FlashMcp, LocalSessionManager> = StreamableHttpService::new(
        move || {
            Ok(FlashMcp {
                app: ctx.clone(),
                lifetime: lifetime.clone(),
                tool_router: FlashMcp::tool_router(),
            })
        },
        Default::default(),
        StreamableHttpServerConfig::default()
            .with_cancellation_token(cancel.child_token())
            .with_allowed_hosts(allowed_hosts)
            .with_allowed_origins(origins),
    );
    let router = Router::new()
        .nest_service("/mcp", service)
        .layer(middleware::from_fn(move |req: Request, next: Next| {
            let stopped = request_lifetime.is_cancelled();
            let outside_lan = lan.is_some_and(|network| {
                !req.extensions()
                    .get::<ConnectInfo<SocketAddr>>()
                    .is_some_and(|peer| network.allows(peer.0.ip()))
            });
            let accepted = req
                .headers()
                .get(AUTHORIZATION)
                .is_some_and(|h| h.as_bytes() == bearer.as_bytes());
            async move {
                if stopped {
                    Err(StatusCode::SERVICE_UNAVAILABLE)
                } else if outside_lan {
                    Err(StatusCode::FORBIDDEN)
                } else if !accepted {
                    Err(StatusCode::UNAUTHORIZED)
                } else {
                    Ok(next.run(req).await)
                }
            }
        }));
    let task = tokio::spawn(async move {
        if let Err(e) = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await
        {
            log::error!("flash MCP listener {address}: {e}");
        }
    });
    Ok(Listener {
        address,
        cancel,
        task,
    })
}

async fn start_lan(app: &AppHandle, port: u16, token: &str) -> Result<Listener, String> {
    let (listener, network) = bind_lan(port).await?;
    serve(app, listener, token, Some(network))
}

#[tauri::command]
pub async fn station_mcp_startup(app: AppHandle, port: Option<NonZeroU16>) -> Result<(), String> {
    let _control = state(&app).1.lock().await;
    let mut s = lock(&app)?;
    let mut config = s.config.clone();
    config.mcp_startup_port = port;
    s.save(config)?;
    s.mcp_startup_error = None;
    Ok(())
}

pub(crate) fn restore_on_startup(app: &AppHandle) -> Result<(), String> {
    let port = lock(app)?.config.mcp_startup_port;
    if let Some(port) = port {
        tauri::async_runtime::block_on(async {
            let _control = state(app).1.lock().await;
            if let Err(error) = start_server(app, port.get()).await {
                lock(app)?.mcp_startup_error = Some(error.clone());
                return Err(error);
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[tauri::command]
pub async fn station_mcp(app: AppHandle, enable: bool, port: u16) -> Result<(), String> {
    let _control = state(&app).1.lock().await;
    if enable {
        return start_server(&app, port).await;
    }
    let server = {
        let mut s = lock(&app)?;
        let server = s.server.take();
        if let Some(server) = &server {
            server.local.cancel.cancel();
            if let Some(lan) = &server.lan {
                lan.cancel.cancel();
            }
        }
        s.last_client = None;
        s.last_rejection = None;
        server
    };
    if let Some(server) = server {
        if let Some(lan) = server.lan {
            lan.stop().await;
        }
        server.local.stop().await;
    }
    activity_changed(&app);
    Ok(())
}

async fn start_server(app: &AppHandle, port: u16) -> Result<(), String> {
    let lan_enabled = {
        let s = lock(app)?;
        if s.server.is_some() {
            return Ok(());
        }
        s.config.mcp_lan_enabled
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|e| format!("无法监听本机端口 {port}：{e}"))?;
    let port = listener.local_addr().map_err(err)?.port();
    {
        let mut s = lock(app)?;
        if s.config.mcp_startup_port.is_some() && s.config.mcp_startup_port != NonZeroU16::new(port)
        {
            let mut config = s.config.clone();
            config.mcp_startup_port = NonZeroU16::new(port);
            s.save(config)?;
        }
    }
    let token = hex::encode(rand::random::<[u8; 32]>());
    let local = serve(app, listener, &token, None)?;
    let (lan, lan_error) = if lan_enabled {
        match start_lan(app, port, &token).await {
            Ok(lan) => (Some(lan), None),
            Err(error) => (None, Some(error)),
        }
    } else {
        (None, None)
    };
    let mut s = lock(app)?;
    s.mcp_startup_error = None;
    s.server = Some(Server {
        local,
        lan,
        token,
        lan_error,
    });
    drop(s);
    activity_changed(app);
    Ok(())
}

#[tauri::command]
pub async fn station_mcp_lan(app: AppHandle, enabled: bool) -> Result<(), String> {
    let _control = state(&app).1.lock().await;
    let (connection, stopped) = {
        let mut s = lock(&app)?;
        if s.config.mcp_lan_enabled != enabled {
            let mut config = s.config.clone();
            config.mcp_lan_enabled = enabled;
            s.save(config)?;
        }
        match s.server.as_mut() {
            Some(server) if !enabled => {
                server.lan_error = None;
                if let Some(lan) = &server.lan {
                    lan.cancel.cancel();
                }
                (None, server.lan.take())
            }
            Some(server) if server.lan.is_none() => (
                Some((server.local.address.port(), server.token.clone())),
                None,
            ),
            _ => (None, None),
        }
    };
    if let Some(listener) = stopped {
        listener.stop().await;
    }
    if let Some((port, token)) = connection {
        let result = start_lan(&app, port, &token).await;
        if let Some(server) = lock(&app)?.server.as_mut() {
            match result {
                Ok(listener) => {
                    server.lan = Some(listener);
                    server.lan_error = None;
                }
                Err(error) => server.lan_error = Some(error),
            }
        }
    }
    activity_changed(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_accepts_only_peers_in_its_private_subnet() {
        let network = LanNetwork {
            ip: Ipv4Addr::new(192, 168, 50, 96),
            netmask: Ipv4Addr::new(255, 255, 255, 0),
        };
        assert!(network.allows("192.168.50.12".parse().unwrap()));
        assert!(!network.allows("192.168.51.12".parse().unwrap()));
        assert!(!network.allows("127.0.0.1".parse().unwrap()));
        assert!(!network.allows("::1".parse().unwrap()));
    }

    #[test]
    fn old_settings_keep_mcp_options_off_and_saved_options_survive_reopening() {
        let legacy: Config = serde_json::from_str(r#"{"recipes":{},"ports":{}}"#).unwrap();
        assert!(!legacy.mcp_lan_enabled);
        assert!(legacy.mcp_startup_port.is_none());
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("station.sqlite");
        let station = Station::open(&path).unwrap();
        station
            .0
            .lock()
            .unwrap()
            .save(Config {
                mcp_lan_enabled: true,
                mcp_startup_port: NonZeroU16::new(18766),
                ..legacy
            })
            .unwrap();
        drop(station);
        let reopened = Station::open(&path).unwrap();
        let settings = reopened.0.lock().unwrap();
        assert!(settings.config.mcp_lan_enabled);
        assert_eq!(settings.config.mcp_startup_port, NonZeroU16::new(18766));
        assert!(settings.server.is_none());
    }
}
