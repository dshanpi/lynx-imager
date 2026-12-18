//! A1 is a separate path from Rockchip raw/erase and the station/MCP whole-disk executor.
mod engine;
pub(crate) mod mcp;
#[cfg(test)]
mod transport_tests;
use super::{Access, Loader, READ_ONLY_ERROR};
use crate::hardware_safety::{HardwareActivityGuard, HardwareSafetyState};
use anyhow::{ensure, Context, Result};
use engine::{Action, Disk, Plan, Record, Table, WriteBlock};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

const PID: u16 = 0x350e;
const TTL: Duration = Duration::from_secs(300);
type Reply<T> = std::result::Result<T, String>;
fn error(e: anyhow::Error) -> String {
    format!("{e:#}")
}
fn root(app: &AppHandle) -> Result<PathBuf> {
    let dir = app
        .path()
        .app_local_data_dir()?
        .join("a1-partition-backups");
    engine::directory(&dir)?;
    Ok(dir)
}
#[derive(Debug, PartialEq, Eq)]
struct Endpoint {
    key: String,
    address: u8,
    physical: String,
}
fn unique_key() -> Result<Endpoint> {
    let mut candidates = vec![];
    for device in rusb::devices()?.iter() {
        let desc = device.device_descriptor()?;
        if (desc.vendor_id(), desc.product_id()) == (0x2207, PID) {
            let ports = device.port_numbers()?;
            ensure!(!ports.is_empty(), "无法确认物理 USB 端口");
            let path = ports
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(".");
            candidates.push((format!("{}:{path}", device.bus_number()), device.address()));
        }
    }
    ensure!(
        candidates.len() == 1,
        "请只连接一台 RK3576，当前 {candidates:?}"
    );
    let (key, address) = candidates.pop().unwrap();
    #[cfg(windows)]
    let physical = crate::station::rk3576_location(&key).map_err(anyhow::Error::msg)?;
    #[cfg(not(windows))]
    let physical = key.clone();
    Ok(Endpoint {
        key,
        address,
        physical,
    })
}

impl Endpoint {
    fn check(&self) -> Result<()> {
        ensure!(
            unique_key()? == *self,
            "ROCKUSB_DISCONNECTED · USB 设备已改变，请重新读取分区"
        );
        Ok(())
    }

    fn connect(&self) -> Result<Loader> {
        #[cfg(windows)]
        if let Some(io) = super::rockusb_windows::Native::open(&self.physical)? {
            return Ok(Loader::new(io, Access::ReadOnly));
        }
        let access = if super::A1_READ_ONLY_BUILD {
            Access::ReadOnly
        } else {
            Access::Partitions
        };
        let loader = Loader::open_usb(&self.key, PID, access).map_err(anyhow::Error::msg)?;
        loader.io.claim().map_err(anyhow::Error::msg)?;
        Ok(loader)
    }
}

impl Disk for Loader {
    fn sectors(&mut self) -> Result<u64> {
        Ok(self.handshake().map_err(anyhow::Error::msg)? as u64)
    }
    fn read(&mut self, lba: u64, b: &mut [u8]) -> Result<()> {
        ensure!(!b.is_empty() && b.len() % 512 == 0, "读取长度必须对齐扇区");
        // Limit each RockUSB request to one driver transfer. Never continue a
        // short transfer by issuing a second command to a possibly changed board.
        for (i, buf) in b.chunks_mut(65536).enumerate() {
            let start = lba.checked_add(i as u64 * 128).context("LBA 越界")?;
            self.command(0x14, start.try_into()?, (buf.len() / 512).try_into()?, buf)
                .map_err(anyhow::Error::msg)
                .with_context(|| format!("读取 LBA {start}"))?;
        }
        Ok(())
    }
    fn write(&mut self, block: WriteBlock<'_>) -> Result<()> {
        ensure!(!self.read_only(), READ_ONLY_ERROR);
        let (lba, b) = block.checked()?;
        self.command(0x15, lba.try_into()?, (b.len() / 512).try_into()?, b)
            .map_err(anyhow::Error::msg)
    }
}

// Handle, exclusive USB claim and application hardware lock travel together. Never reopen a
// port by name between inspect, snapshot, confirmation and write.
struct Session {
    endpoint: Endpoint,
    loader: Loader,
    _guard: HardwareActivityGuard,
    key: String,
    identity: String,
    token: String,
    created: Instant,
    plan: Option<Plan>,
}
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static RUNNING: Mutex<Option<(String, Arc<AtomicBool>)>> = Mutex::new(None);

fn park(mut session: Session) -> Result<String> {
    let token = format!("{:032x}", rand::random::<u128>());
    session.token = token.clone();
    session.created = Instant::now();
    *SESSION.lock().map_err(|_| anyhow::anyhow!("会话锁错误"))? = Some(session);
    let expiry = token.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(TTL).await;
        // A full p3 read can take much longer than TTL. Expire only an idle
        // confirmation, never cancel a running backup, write or verification.
        if let Ok(mut pending) = SESSION.lock() {
            if pending.as_ref().is_some_and(|s| s.token == expiry) {
                pending.take();
            }
        }
    });
    Ok(token)
}
fn take(token: &str) -> Result<Session> {
    let mut pending = SESSION.lock().map_err(|_| anyhow::anyhow!("会话锁错误"))?;
    ensure!(
        pending.as_ref().is_some_and(|s| s.token == token),
        "请重新读取分区"
    );
    let session = pending.take().unwrap();
    ensure!(
        session.created.elapsed() < TTL,
        "会话已过期，请重新读取分区"
    );
    crate::flash_owner::check_start("openrockcli").map_err(anyhow::Error::msg)?;
    session.endpoint.check()?;
    Ok(session)
}

#[derive(Serialize, Clone)]
struct Progress<'a> {
    stage: &'a str,
    done: u64,
    total: u64,
}
fn run<T>(
    app: &AppHandle,
    token: &str,
    op: impl FnOnce(&mut engine::Progress) -> Result<T>,
) -> Result<T> {
    let stop = Arc::new(AtomicBool::new(false));
    *RUNNING.lock().unwrap() = Some((token.into(), stop.clone()));
    let mut last = Instant::now();
    let mut previous = String::new();
    let result = op(&mut |stage, done, total| {
        ensure!(!stop.load(Ordering::Acquire), "操作已停止");
        if stage != previous || done == total || last.elapsed() >= Duration::from_millis(250) {
            let _ = app.emit("imager-a1-progress", Progress { stage, done, total });
            previous = stage.to_string();
            last = Instant::now();
        }
        Ok(())
    });
    RUNNING.lock().unwrap().take();
    result
}

#[derive(Serialize)]
pub struct Inspection {
    read_only: bool,
    transport: &'static str,
    export_allowed: bool,
    token: String,
    identity: String,
    table: Table,
    records: Vec<Record>,
    directory: String,
}
fn open(app: &AppHandle, endpoint: Endpoint) -> Result<(Session, Table)> {
    let key = endpoint.key.clone();
    let guard = app
        .state::<HardwareSafetyState>()
        .try_begin("Imager", "A1 分区维护", key.clone())
        .map_err(anyhow::Error::msg)?;
    crate::flash_owner::check_start("openrockcli").map_err(anyhow::Error::msg)?;
    endpoint.check()?;
    let mut loader = endpoint.connect()?;
    endpoint.check()?;
    let table = engine::inspect(&mut loader)
        .with_context(|| format!("{} · USB {key} · {}", loader.io.name(), endpoint.physical))?;
    endpoint.check()?;
    let identity = table.identity();
    Ok((
        Session {
            endpoint,
            loader,
            _guard: guard,
            key,
            identity,
            token: String::new(),
            created: Instant::now(),
            plan: None,
        },
        table,
    ))
}

#[tauri::command]
pub async fn imager_a1_inspect(app: AppHandle, key: String) -> Reply<Inspection> {
    tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        let endpoint = unique_key()?;
        ensure!(
            endpoint.key == key,
            "期望 USB {key}，当前 USB {}",
            endpoint.key
        );
        let (session, table) = open(&app, endpoint)?;
        let read_only = session.loader.read_only();
        let transport = session.loader.io.name();
        let identity = session.identity.clone();
        let dir = root(&app)?;
        let records = engine::records(&dir)?;
        let token = park(session)?;
        Ok(Inspection {
            read_only,
            transport,
            export_allowed: !table.a1_layout || table.compatible,
            token,
            identity,
            table,
            records,
            directory: dir.display().to_string(),
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(error)
}

#[derive(Serialize)]
pub struct Preview {
    token: String,
    digest: String,
    plan: serde_json::Value,
}

#[tauri::command]
pub async fn imager_a1_export(
    app: AppHandle,
    token: String,
    partition: usize,
) -> Reply<engine::Export> {
    tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        let mut session = take(&token)?;
        ensure!(session.plan.is_none(), "请重新读取分区");
        let dir = root(&app)?;
        run(&app, &token, |progress| {
            engine::export(
                &mut session.loader,
                &dir,
                &session.identity,
                partition,
                progress,
            )
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(error)
}

#[tauri::command]
pub async fn imager_a1_prepare(app: AppHandle, token: String, request: Action) -> Reply<Preview> {
    tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        let mut session = take(&token)?;
        ensure!(session.plan.is_none(), "请重新读取分区");
        let dir = root(&app)?;
        ensure!(
            !session.loader.read_only() || !matches!(request, Action::Restore { .. }),
            READ_ONLY_ERROR
        );
        let plan = run(&app, &token, |progress| {
            engine::prepare(
                &mut session.loader,
                &dir,
                &session.key,
                &session.identity,
                request,
                progress,
            )
        })?;
        let digest = plan.digest()?;
        let view = serde_json::to_value(&plan)?;
        let token = if plan.executable() && !session.loader.read_only() {
            session.plan = Some(plan);
            park(session)?
        } else {
            String::new()
        };
        Ok(Preview {
            token,
            digest,
            plan: view,
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(error)
}

#[tauri::command]
pub async fn imager_a1_execute(
    app: AppHandle,
    token: String,
    digest: String,
    confirmation: String,
    acknowledged: bool,
) -> Reply<Record> {
    tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        let mut session = take(&token)?;
        ensure!(!session.loader.read_only(), READ_ONLY_ERROR);
        let plan = session.plan.take().context("需要已验证的烧录计划")?;
        ensure!(
            acknowledged
                && confirmation == format!("A1 {}", session.key)
                && digest == plan.digest()?,
            "设备或计划确认不匹配"
        );
        let dir = root(&app)?;
        run(&app, &token, |progress| {
            engine::execute(&mut session.loader, &dir, plan, progress)
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(error)
}

#[tauri::command]
pub fn imager_a1_cancel(token: String) -> Reply<()> {
    let mut pending = SESSION.lock().map_err(|e| e.to_string())?;
    if pending.as_ref().is_some_and(|s| s.token == token) {
        pending.take();
    }
    if let Some((active, flag)) = RUNNING.lock().map_err(|e| e.to_string())?.as_ref() {
        if *active == token {
            flag.store(true, Ordering::Release);
        }
    }
    Ok(())
}
