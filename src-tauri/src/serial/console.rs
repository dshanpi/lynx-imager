//! One OS reader, bounded replay and independent UI / MCP cursors.
//! Only an explicit desktop action can share a currently open console.
use super::{commands, SerialPortConfiguration, SerialPortHandle, SerialSink, SerialState};
use base64::{engine::general_purpose::STANDARD, Engine};
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::Write;
use std::sync::{atomic::Ordering, Arc, MutexGuard};
use tauri::{AppHandle, Manager};
use tokio_util::sync::CancellationToken;

const MAX_LOG: usize = 2 * 1024 * 1024;
const MAX_FRAMES: usize = 8192;
const MAX_SEND: usize = 4096;
const STALE: &str = "SERIAL_SESSION_CHANGED · 串口会话已变化，请重新选择";
const DENIED: &str = "SERIAL_NOT_SHARED · 未共享、连接已断开或共享已变更";
const LOCK: &str = "SERIAL_LOCK";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Access {
    Off,
    Read,
    ReadWrite,
}

struct Share {
    id: String,
    access: Access,
    start: u64,
    lifetime: CancellationToken,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Source {
    Rx,
    User,
    Agent,
}

#[derive(Clone, Serialize)]
struct Frame {
    source: Source,
    data: Vec<u8>,
}

pub(crate) struct Stream {
    id: String,
    frames: VecDeque<Frame>,
    size: usize,
    next: u64,
    rx: u64,
    tx: u64,
    share: Option<Share>,
}

fn new_id() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

impl Stream {
    pub(super) fn new() -> Self {
        Self {
            id: new_id(),
            frames: VecDeque::new(),
            size: 0,
            next: 0,
            rx: 0,
            tx: 0,
            share: None,
        }
    }

    pub(super) fn receive(&mut self, data: &[u8]) {
        self.push(Source::Rx, data);
    }

    fn push(&mut self, source: Source, data: &[u8]) {
        if source == Source::Rx {
            self.rx += data.len() as u64;
        } else {
            self.tx += data.len() as u64;
        }
        self.frames.push_back(Frame {
            source,
            data: data.to_vec(),
        });
        self.size += data.len();
        self.next += 1;
        while self.size > MAX_LOG || self.frames.len() > MAX_FRAMES {
            self.size -= self.frames.pop_front().unwrap().data.len();
        }
    }

    fn set_share(&mut self, access: Access, lifetime: CancellationToken) {
        self.share = (access != Access::Off).then(|| Share {
            id: new_id(),
            access,
            start: self.next,
            lifetime,
        });
    }

    fn grant(&self) -> Option<&Share> {
        self.share.as_ref().filter(|g| !g.lifetime.is_cancelled())
    }

    fn authorize(&self, id: &str, write: bool) -> Result<&Share, String> {
        let grant = self.grant().filter(|g| g.id == id).ok_or(DENIED)?;
        if write && grant.access != Access::ReadWrite {
            return Err("SERIAL_READ_ONLY · 本次共享仅允许读取".into());
        }
        Ok(grant)
    }

    fn page(&self, cursor: u64, max: usize) -> Result<(Vec<&Frame>, u64, bool), String> {
        if cursor > self.next {
            return Err("SERIAL_CURSOR · 游标超出当前会话".into());
        }
        let first = self.next - self.frames.len() as u64;
        let start = first.max(cursor);
        let mut count = 0;
        let frames: Vec<_> = self
            .frames
            .range((start - first) as usize..)
            .take(512)
            .take_while(|frame| {
                count += frame.data.len();
                count <= max
            })
            .collect();
        let next = start + frames.len() as u64;
        Ok((frames, next, cursor < first))
    }

    fn agent_read(&self, id: &str, cursor: Option<u64>) -> Result<Value, String> {
        let grant = self.authorize(id, false)?;
        let cursor = cursor.unwrap_or(grant.start);
        if cursor < grant.start {
            return Err("SERIAL_CURSOR · 不能读取开启共享前的内容".into());
        }
        let (frames, next, lost) = self.page(cursor, 32 * 1024)?;
        // Never expose locally typed text. The device may of course echo input.
        let data: Vec<u8> = frames
            .iter()
            .filter(|f| f.source == Source::Rx)
            .flat_map(|f| f.data.iter().copied())
            .collect();
        Ok(
            json!({"nextCursor":next, "lost":lost, "hasMore":next < self.next,
            "text":String::from_utf8_lossy(&data), "dataBase64":STANDARD.encode(&data)}),
        )
    }

    fn transmit(
        &mut self,
        writer: &mut impl Write,
        id: &str,
        agent: Option<&CancellationToken>,
        text: &str,
    ) -> Result<(), String> {
        let source = if let Some(token) = agent {
            check_live(token)?;
            self.authorize(id, true)?;
            Source::Agent
        } else {
            if self.id != id {
                return Err(STALE.into());
            }
            Source::User
        };
        if text.is_empty() || text.len() > MAX_SEND {
            return Err("SERIAL_LENGTH · 单次发送限制为 1 至 4096 字节".into());
        }
        let bytes = text.as_bytes();
        writer
            .write_all(bytes)
            .and_then(|_| writer.flush())
            .map_err(|_| "SERIAL_TX_FAILED · 发送未确认，请核对设备输出，勿自动重发".to_string())?;
        self.push(source, bytes);
        Ok(())
    }
}

fn stream(handle: &SerialPortHandle) -> Result<MutexGuard<'_, Stream>, String> {
    match &handle.sink {
        SerialSink::Console(log) => log.lock().map_err(|_| LOCK.into()),
        _ => Err(STALE.into()),
    }
}

pub(super) fn local_session<'a>(
    handle: Option<&'a SerialPortHandle>,
    id: &str,
) -> Result<MutexGuard<'a, Stream>, String> {
    let log = stream(handle.ok_or(STALE)?)?;
    if log.id != id {
        return Err(STALE.into());
    }
    Ok(log)
}

fn connected(handle: &SerialPortHandle) -> bool {
    !handle.disconnected.load(Ordering::Acquire) && !handle.stop_flag.load(Ordering::Acquire)
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Action {
    Open {
        device: commands::SerialPortInfo,
        baud_rate: u32,
    },
    Close {
        port: String,
        session_id: String,
    },
    Share {
        port: String,
        session_id: String,
        access: Access,
        lan: bool,
    },
    Send {
        port: String,
        session_id: String,
        text: String,
    },
}

fn hardware(
    app: &AppHandle,
    port: &str,
    operation: &str,
) -> Result<crate::hardware_safety::HardwareActivityGuard, String> {
    crate::hardware_safety::ensure_idle(app, operation)?;
    app.state::<crate::hardware_safety::HardwareSafetyState>()
        .try_begin("串口", operation, port)
}

#[tauri::command]
pub(crate) async fn serial_console_action(app: AppHandle, action: Action) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Arc<SerialState>>();
        match action {
            Action::Open { device, baud_rate } => {
                if !(300..=4_000_000).contains(&baud_rate) {
                    return Err("SERIAL_BAUD · 波特率超出范围".into());
                }
                let port = device.name;
                let _guard = hardware(&app, &port, "打开串口")?;
                let devices = commands::enumerate_ports()?;
                let mut matches = devices.iter().filter(|d| d.name == port);
                let found = matches
                    .next()
                    .ok_or("SERIAL_OFFLINE · 串口已离线，请刷新")?;
                if matches.next().is_some()
                    || found.vid != device.vid
                    || found.pid != device.pid
                    || found.interface_number != device.interface_number
                    || found.serial_number != device.serial_number
                {
                    return Err("SERIAL_DEVICE_CHANGED · 串口设备已改变，请刷新".into());
                }
                commands::open_port(
                    &state,
                    app.clone(),
                    port,
                    SerialPortConfiguration {
                        baud_rate,
                        data_bits: 8,
                        stop_bits: 1,
                        parity: "none".into(),
                        flow_control: "none".into(),
                    },
                    None,
                    true,
                )
            }
            Action::Close { port, session_id } => {
                let _guard = hardware(&app, &port, "关闭串口")?;
                commands::close_port(&state, &port, Some(&session_id))
            }
            Action::Share {
                port,
                session_id,
                access,
                lan,
            } => {
                // Revocation is always allowed, including during a hardware task.
                let lifetime = if access == Access::Off {
                    CancellationToken::new()
                } else {
                    crate::station::mcp::serial_lifetime(&app, lan)?
                };
                let ports = state.ports.lock().map_err(|_| LOCK)?;
                let handle = ports.get(&port).ok_or(STALE)?;
                let mut log = local_session(Some(handle), &session_id)?;
                if access != Access::Off && !connected(handle) {
                    return Err(STALE.into());
                }
                log.set_share(access, lifetime);
                log::info!("Serial sharing port={port} access={access:?}");
                Ok(())
            }
            Action::Send {
                port,
                session_id,
                text,
            } => send(&app, &state, &port, &session_id, &text, None),
        }
    })
    .await
    .map_err(|_| "SERIAL_TASK_FAILED".to_string())?
}

fn send(
    app: &AppHandle,
    state: &SerialState,
    port: &str,
    id: &str,
    text: &str,
    agent: Option<&CancellationToken>,
) -> Result<(), String> {
    let _guard = hardware(app, port, "串口发送")?;
    let ports = state.ports.lock().map_err(|_| LOCK)?;
    let handle = ports.get(port).filter(|h| connected(h)).ok_or(DENIED)?;
    let mut writer = handle.writer.lock().map_err(|_| LOCK)?;
    let mut log = stream(handle)?;
    log.transmit(&mut *writer, id, agent, text)?;
    log::info!(
        "Console TX port={port} agent={} bytes={}",
        agent.is_some(),
        text.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Replay {
    port: String,
    session_id: String,
    frames: Vec<Frame>,
    next_cursor: u64,
    has_more: bool,
    lost: bool,
}

#[derive(Serialize)]
pub(crate) struct ConsoleView {
    sessions: Vec<Value>,
    output: Option<Replay>,
}

impl Stream {
    fn replay(
        &self,
        port: &str,
        session_id: Option<&str>,
        cursor: Option<u64>,
    ) -> Result<Replay, String> {
        let start = if session_id == Some(&self.id) {
            cursor.unwrap_or(0)
        } else {
            0
        };
        let (frames, next_cursor, lost) = self.page(start, 64 * 1024)?;
        Ok(Replay {
            port: port.to_owned(),
            session_id: self.id.clone(),
            frames: frames.into_iter().cloned().collect(),
            next_cursor,
            has_more: next_cursor < self.next,
            lost,
        })
    }
}

// Serialize the bounded snapshot off the window thread and outside the reader lock.
#[tauri::command]
pub(crate) async fn serial_console_view(
    port: Option<String>,
    session_id: Option<String>,
    cursor: Option<u64>,
    state: tauri::State<'_, Arc<SerialState>>,
) -> Result<ConsoleView, String> {
    let ports = state.ports.lock().map_err(|_| LOCK)?;
    let mut sessions = Vec::new();
    let mut output = None;
    for (name, handle) in ports.iter() {
        if !matches!(handle.sink, SerialSink::Console(_)) {
            continue;
        }
        let log = stream(handle)?;
        let online = connected(handle);
        let access = log
            .grant()
            .filter(|_| online)
            .map_or(Access::Off, |g| g.access);
        sessions.push(json!({"port":name, "sessionId":log.id, "connected":online,
            "baudRate":handle.configuration.baud_rate, "access":access,
            "rx":log.rx, "tx":log.tx, "endCursor":log.next}));
        if port.as_ref() == Some(name) {
            output = Some(log.replay(name, session_id.as_deref(), cursor)?);
        }
    }
    Ok(ConsoleView { sessions, output })
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AgentRead {
    port: String,
    session_id: String,
    cursor: Option<u64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AgentWrite {
    port: String,
    session_id: String,
    text: String,
}

fn check_live(token: &CancellationToken) -> Result<(), String> {
    if token.is_cancelled() {
        Err("SERIAL_STOPPED".into())
    } else {
        Ok(())
    }
}

pub(crate) fn sessions(app: &AppHandle, token: &CancellationToken) -> Result<String, String> {
    let state = app.state::<Arc<SerialState>>();
    let ports = state.ports.lock().map_err(|_| LOCK)?;
    check_live(token)?;
    let mut list = Vec::new();
    for (port, handle) in ports.iter().filter(|(_, h)| connected(h)) {
        if !matches!(handle.sink, SerialSink::Console(_)) {
            continue;
        }
        let log = stream(handle)?;
        if let Some(grant) = log.grant() {
            list.push(
                json!({"port":port,"sessionId":grant.id,"access":grant.access,
                "baudRate":handle.configuration.baud_rate, "endCursor":log.next}),
            );
        }
    }
    Ok(json!({"sessions":list}).to_string())
}

pub(crate) fn read(
    app: &AppHandle,
    token: &CancellationToken,
    req: AgentRead,
) -> Result<String, String> {
    let state = app.state::<Arc<SerialState>>();
    let ports = state.ports.lock().map_err(|_| LOCK)?;
    let handle = ports
        .get(&req.port)
        .filter(|h| connected(h))
        .ok_or(DENIED)?;
    let log = stream(handle).map_err(|_| DENIED)?;
    check_live(token)?;
    log.agent_read(&req.session_id, req.cursor)
        .map(|v| v.to_string())
}

pub(crate) async fn write(
    app: AppHandle,
    token: CancellationToken,
    req: AgentWrite,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Arc<SerialState>>();
        send(
            &app,
            &state,
            &req.port,
            &req.session_id,
            &req.text,
            Some(&token),
        )?;
        Ok(json!({"sent":req.text.len()}).to_string())
    })
    .await
    .map_err(|_| "SERIAL_TASK_FAILED".to_string())?
}
