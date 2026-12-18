//! Explicitly paired Linux eMMC reader. The trusted parent owns the authenticated
//! board connection. Only R4's separately gated adapter may send a scoped permit.
use super::*;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    sync::mpsc,
};
use windows::Win32::{
    Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAGS, HANDLE_FLAG_INHERIT},
    Storage::FileSystem::{GetFileType, FILE_TYPE_PIPE},
};

pub(super) const SECTORS: u64 = 122_142_720;
// Pin the bridge attestation and saved route to one port per executable.
#[cfg(feature = "a1-com117")]
pub(crate) const SERIAL_PORT: &str = "COM117";
#[cfg(not(feature = "a1-com117"))]
pub(crate) const SERIAL_PORT: &str = "COM114";
const MAX: usize = 1024 * 1024;
const ENV: &str = "LYNX_A1_RO_PIPES";
const RAM_ENV: &str = "LYNX_A1_RAM_PIPES";
#[cfg(feature = "a1-ram-maintenance")]
pub(super) mod ram;
const LOST: &str = "LINUX_RO_DISCONNECTED · 只读通道已失效，请重新配对";

#[cfg(test)]
mod tests;

#[derive(Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Proof {
    challenge: String,
    board: String,
    chip: String,
    serial_port: String,
    boot_id: String,
    cid_sha256: String,
    mbr_sha256: String,
    device: String,
    sector_size: u64,
    sectors: u64,
    read_only: bool,
    no_rw_mounts: bool,
    p3_unmounted: bool,
    no_swap: bool,
    ram_root: Option<bool>,
}

fn is_hex(s: &str, size: usize) -> bool {
    s.len() == size
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && s.bytes().any(|b| b != b'0')
}

impl Proof {
    fn validate(mut self, challenge: &str, pinned: Option<&Self>, ram: bool) -> Result<Self> {
        ensure!(
            self.challenge == challenge,
            "LINUX_RO_CHALLENGE · 本次挑战不匹配"
        );
        self.challenge.clear();
        ensure!(
            self.serial_port == SERIAL_PORT,
            "LINUX_RO_SERIAL · 本版需要 {SERIAL_PORT} 的实机配对证明"
        );
        ensure!(
            self.board == "DshanPi-A1"
                && self.chip == "RK3576"
                && self.device == "/dev/mmcblk0"
                && self.sector_size == 512
                && self.sectors == SECTORS,
            "LINUX_RO_DEVICE · 板型、配对串口、块设备或容量不符"
        );
        let safe = if ram {
            cfg!(feature = "a1-ram-maintenance") && self.ram_root == Some(true)
        } else {
            self.read_only && self.ram_root.is_none()
        };
        ensure!(
            safe && self.no_rw_mounts && self.p3_unmounted && self.no_swap,
            "LINUX_RO_UNSAFE · 未确认只读或 RAM 维护环境、挂载或交换状态异常"
        );
        ensure!(
            self.boot_id.split('-').map(str::len).eq([8, 4, 4, 4, 12])
                && is_hex(&self.boot_id.replace('-', ""), 32)
                && is_hex(&self.cid_sha256, 64)
                && is_hex(&self.mbr_sha256, 64),
            "LINUX_RO_IDENTITY · 缺少有效的启动 ID、CID 或 MBR 摘要"
        );
        ensure!(
            pinned.is_none_or(|p| p == &self),
            "LINUX_RO_CHANGED · 启动或设备身份改变"
        );
        Ok(self)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attested {
    seq: u64,
    attestation: Proof,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    seq: u64,
    offset: u64,
    length: usize,
    sha256: String,
}

enum Request {
    Attest,
    Read {
        offset: u64,
        length: usize,
    },
    #[cfg(feature = "a1-ram-maintenance")]
    Maintenance(ram::Frame),
    #[cfg(feature = "a1-ram-maintenance")]
    Disconnect,
}
enum Response {
    Proof(Proof),
    Bytes(Vec<u8>),
    #[cfg(feature = "a1-ram-maintenance")]
    Ack,
}

struct Wire<R, W> {
    reader: R,
    writer: W,
    seq: u64,
    pinned: Option<Proof>,
    ram: bool,
}
impl<R: BufRead, W: Write> Wire<R, W> {
    fn header<T: serde::de::DeserializeOwned>(&mut self, request: Value) -> Result<T> {
        self.packet(request, &[])
    }
    fn packet<T: serde::de::DeserializeOwned>(&mut self, request: Value, data: &[u8]) -> Result<T> {
        let mut encoded = serde_json::to_vec(&request)?;
        encoded.push(b'\n');
        self.writer.write_all(&encoded).context(LOST)?;
        self.writer.write_all(data).context(LOST)?;
        self.writer.flush().context(LOST)?;
        let mut frame = Vec::new();
        self.reader
            .by_ref()
            .take(4097)
            .read_until(b'\n', &mut frame)
            .context(LOST)?;
        ensure!(frame.len() <= 4096 && frame.pop() == Some(b'\n'), LOST);
        serde_json::from_slice(&frame).map_err(|_| anyhow!("LINUX_RO_FRAME · 响应头无效"))
    }

    fn exchange(&mut self, op: Request) -> Result<Response> {
        self.seq = self.seq.checked_add(1).context(LOST)?;
        let seq = self.seq;
        match op {
            Request::Attest => {
                let challenge = nonce();
                let reply: Attested =
                    self.header(json!({"op":"attest","seq":seq,"challenge":challenge}))?;
                ensure!(reply.seq == seq, "LINUX_RO_SEQUENCE · 证明序号不匹配");
                let proof =
                    reply
                        .attestation
                        .validate(&challenge, self.pinned.as_ref(), self.ram)?;
                self.pinned = Some(proof.clone());
                Ok(Response::Proof(proof))
            }
            Request::Read { offset, length } => {
                ensure!(self.pinned.is_some(), LOST);
                ensure!(
                    offset % 512 == 0
                        && (512..=MAX).contains(&length)
                        && length % 512 == 0
                        && offset <= SECTORS * 512 - length as u64,
                    "LINUX_RO_RANGE · 请求越界"
                );
                let reply: Header =
                    self.header(json!({"op":"read","seq":seq,"offset":offset,"length":length}))?;
                ensure!(
                    (reply.seq, reply.offset, reply.length) == (seq, offset, length),
                    "LINUX_RO_SEQUENCE · 读取序号、偏移或长度不匹配"
                );
                let mut buf = vec![0; length];
                self.reader
                    .read_exact(&mut buf)
                    .context("LINUX_RO_SHORT_READ · 读取中断")?;
                ensure!(
                    hex::encode(Sha256::digest(&buf)) == reply.sha256,
                    "LINUX_RO_DIGEST · 数据块摘要不符"
                );
                if offset == 0 {
                    ensure!(
                        hex::encode(Sha256::digest(&buf[..512]))
                            == self.pinned.as_ref().context(LOST)?.mbr_sha256,
                        "LINUX_RO_MBR · 实读 MBR 与配对信息不符"
                    );
                }
                ensure!(
                    engine::reject_fill(offset / 512, &buf).is_ok(),
                    "LINUX_RO_FILL · LBA {} 数据块检测到 0xCC 填充",
                    offset / 512
                );
                Ok(Response::Bytes(buf))
            }
            #[cfg(feature = "a1-ram-maintenance")]
            Request::Maintenance(frame) => {
                ensure!(
                    self.ram
                        && self
                            .pinned
                            .as_ref()
                            .is_some_and(|p| !p.read_only && p.ram_root == Some(true)),
                    READ_ONLY_ERROR
                );
                frame.send(self, seq)?;
                Ok(Response::Ack)
            }
            #[cfg(feature = "a1-ram-maintenance")]
            Request::Disconnect => bail!(LOST),
        }
    }
}

type Call = (Request, mpsc::SyncSender<Result<Response>>);
struct Link {
    tx: mpsc::SyncSender<Call>,
    failed: AtomicBool,
    ram: bool,
}
impl Link {
    fn start<R: BufRead + Send + 'static, W: Write + Send + 'static>(
        reader: R,
        writer: W,
        ram: bool,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Call>(1);
        std::thread::Builder::new()
            .name("a1-linux-ro".into())
            .spawn(move || {
                let mut wire = Wire {
                    reader,
                    writer,
                    seq: 0,
                    pinned: None,
                    ram,
                };
                for (op, reply) in rx {
                    let result = wire.exchange(op);
                    let stop = result.is_err();
                    if reply.send(result).is_err() || stop {
                        break;
                    }
                }
            })?;
        Ok(Self {
            tx,
            failed: AtomicBool::new(false),
            ram,
        })
    }
    fn request(&self, op: Request) -> Result<Response> {
        ensure!(!self.failed.load(Ordering::Acquire), LOST);
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx.try_send((op, tx)).map_err(|_| anyhow!(LOST))?;
        let reply = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(anyhow!(
                "LINUX_RO_TIMEOUT · 30 秒内未收到完整应答，通道已失效"
            )),
            Err(_) => Err(anyhow!(LOST)),
        };
        if reply.is_err() {
            self.failed.store(true, Ordering::Release);
        }
        reply
    }
    fn attest(&self) -> Result<Proof> {
        let Response::Proof(p) = self.request(Request::Attest)? else {
            bail!(LOST)
        };
        Ok(p)
    }
}

pub(crate) struct Bridge(Option<Arc<Link>>);
impl Bridge {
    pub(crate) fn inherited(authorized: bool, ram: bool) -> Result<Self> {
        ensure!(
            !ram || cfg!(feature = "a1-ram-maintenance"),
            READ_ONLY_ERROR
        );
        ensure!(
            std::env::var_os(if ram { ENV } else { RAM_ENV }).is_none(),
            "Linux 通道冲突"
        );
        let Some(raw) = std::env::var_os(if ram { RAM_ENV } else { ENV }) else {
            ensure!(!ram, "缺少 RAM 私有通道");
            return Ok(Self(None));
        };
        ensure!(authorized, "Linux RO requires original authorization");
        let (r, w) = raw.to_str().and_then(|s| s.split_once(',')).context(LOST)?;
        let r = HANDLE(r.parse::<usize>()? as _);
        let w = HANDLE(w.parse::<usize>()? as _);
        let stdio = [
            io::stdin().as_raw_handle(),
            io::stdout().as_raw_handle(),
            io::stderr().as_raw_handle(),
        ];
        ensure!(r != w, LOST);
        // Only the two inherited, private handles are owned by this executable.
        // Strip the inheritance bit before starting the WebView or any other task.
        for h in [r, w] {
            ensure!(
                !h.is_invalid()
                    && !stdio.contains(&h.0)
                    && unsafe { GetFileType(h) == FILE_TYPE_PIPE },
                LOST
            );
            unsafe {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))?;
            }
        }
        let (reader, writer) = unsafe { (File::from_raw_handle(r.0), File::from_raw_handle(w.0)) };
        Ok(Self(Some(Arc::new(Link::start(
            BufReader::new(reader),
            writer,
            ram,
        )?))))
    }
}
pub(crate) fn active(app: &AppHandle) -> bool {
    app.state::<Bridge>().0.is_some()
}
pub(crate) fn is_ram(app: &AppHandle) -> bool {
    app.state::<Bridge>().0.as_ref().is_some_and(|v| v.ram)
}

pub(super) struct Device {
    app: AppHandle,
    grant: PartitionGrant,
    lifetime: CancellationToken,
    link: Arc<Link>,
    proof: Proof,
    last: Instant,
}
impl Device {
    pub(super) fn name(&self) -> &'static str {
        if self.link.ram {
            "linux-ram"
        } else {
            "linux-ro"
        }
    }
    pub(super) fn read_only(&self) -> bool {
        !cfg!(feature = "a1-ram-maintenance") || !self.link.ram || self.proof.read_only
    }
    pub(super) fn summary(&self) -> Value {
        json!({"serial_port":self.proof.serial_port,"device":self.proof.device,"boot_id":self.proof.boot_id,
            "cid_sha256":self.proof.cid_sha256,"mbr_sha256":self.proof.mbr_sha256,
            "binding_source":"saved_usb8_and_parent_serial_pairing","usb_probed":false,
            "read_only":self.read_only(),"ram_root":self.proof.ram_root,"no_rw_mounts":true,"p3_unmounted":true,"no_swap":true})
    }
    pub(super) fn check(&self) -> Result<()> {
        ensure!(!self.lifetime.is_cancelled(), "MCP 服务已停止");
        ensure!(
            PartitionGrant::get(&self.app, &self.grant.port, &self.grant.product)
                .map_err(anyhow::Error::msg)?
                == self.grant,
            "LINUX_RO_BINDING · 原授权已改变"
        );
        ensure!(self.link.attest()? == self.proof, "LINUX_RO_CHANGED");
        Ok(())
    }
}
impl Disk for Device {
    fn sectors(&mut self) -> Result<u64> {
        self.check()?;
        Ok(SECTORS)
    }
    fn read(&mut self, lba: u64, b: &mut [u8]) -> Result<()> {
        ensure!(
            !b.is_empty()
                && b.len() % 512 == 0
                && lba
                    .checked_add((b.len() / 512) as u64)
                    .is_some_and(|n| n <= SECTORS),
            "LINUX_RO_RANGE"
        );
        for (index, chunk) in b.chunks_mut(MAX).enumerate() {
            ensure!(!self.lifetime.is_cancelled(), "MCP 服务已停止");
            if self.last.elapsed() >= Duration::from_secs(10) {
                self.check()?;
                self.last = Instant::now();
            }
            let offset = lba * 512 + (index * MAX) as u64;
            let Response::Bytes(data) = self.link.request(Request::Read {
                offset,
                length: chunk.len(),
            })?
            else {
                bail!(LOST)
            };
            chunk.copy_from_slice(&data);
        }
        Ok(())
    }
    fn write(&mut self, _: WriteBlock<'_>) -> Result<()> {
        bail!(READ_ONLY_ERROR)
    }
}
pub(super) fn open_device(
    app: &AppHandle,
    grant: &PartitionGrant,
    life: &CancellationToken,
) -> Result<(McpSession, Table)> {
    let guard = app
        .state::<HardwareSafetyState>()
        .try_begin(
            "Imager",
            "A1 Linux 分区维护",
            format!("{SERIAL_PORT} · USB 8"),
        )
        .map_err(anyhow::Error::msg)?;
    let link = app.state::<Bridge>().0.clone().context(LOST)?;
    let proof = link.attest()?;
    let key = if link.ram {
        format!(
            "linux-ram:{}:{}:{}",
            proof.serial_port,
            proof.cid_sha256,
            digest(&json!(grant))?
        )
    } else {
        format!("linux-ro:{}:{}", proof.serial_port, proof.cid_sha256)
    };
    let mut device = Device {
        app: app.clone(),
        grant: grant.clone(),
        lifetime: life.clone(),
        link,
        proof,
        last: Instant::now(),
    };
    let table =
        engine::inspect(&mut device).with_context(|| format!("A1 Linux · {SERIAL_PORT}"))?;
    // Interrupted p1/p2 may have lost a filesystem header. Never relax the MBR,
    // p3 or CID checks. Only a recorded interrupted update can enter recovery.
    let recovery = !device.read_only()
        && table.valid_data_partition()
        && !table.compatible
        && engine::records(&root(app)?)?.iter().any(|r| {
            r.matches(&key, &table.identity()) && json!(r)["journal"]["status"] == "NEEDS_RECOVERY"
        });
    ensure!(
        table.a1_layout && (table.compatible || recovery),
        "LINUX_RO_LAYOUT · A1 分区校验失败 {}",
        table.reason
    );
    Ok((
        McpSession {
            loader: Source::Linux(device),
            _guard: guard,
            key,
            identity: table.identity(),
        },
        table,
    ))
}
