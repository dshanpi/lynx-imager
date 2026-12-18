//! RockUSB Loader maintenance. Keep the probed device handle through confirmation:
//! a replacement board on the same hub port must never inherit an erase request.
use rusb::{DeviceHandle, Direction, GlobalContext, TransferType};
use serde::Serialize;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub(crate) mod partitions;

const CONFIRM_WINDOW: Duration = Duration::from_secs(60);
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(30);
const CHUNK_SECTORS: u32 = 16384;
// Opt-in local validation build. Never use a runtime setting to elevate a
// read-only session. Native rockusb.sys is read-only in every build.
pub(crate) const A1_READ_ONLY_BUILD: bool =
    cfg!(feature = "a1-ui-test") || option_env!("LYNX_A1_READ_ONLY").is_some();

#[cfg(windows)]
mod rockusb_windows;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Maintenance,
    Partitions,
    ReadOnly,
}

const READ_ONLY_ERROR: &str =
    "ROCKUSB_READ_ONLY · 本次分区会话仅允许预览和备份，禁止写入、擦除和恢复";

trait Bulk: Send {
    fn send(&mut self, bytes: &[u8]) -> Result<usize, String>;
    fn receive(&mut self, bytes: &mut [u8]) -> Result<usize, String>;
    fn release(&self) -> Result<(), String> {
        Ok(())
    }
    fn claim(&self) -> Result<(), String> {
        Ok(())
    }
    fn name(&self) -> &'static str;
}

struct Loader {
    io: Box<dyn Bulk>,
    tag: u32,
    access: Access,
    failed: bool,
}

struct Usb {
    handle: DeviceHandle<GlobalContext>,
    interface: u8,
    input: u8,
    output: u8,
}

impl Bulk for Usb {
    fn name(&self) -> &'static str {
        "libusb"
    }
    fn send(&mut self, bytes: &[u8]) -> Result<usize, String> {
        self.handle
            .write_bulk(self.output, bytes, TRANSFER_TIMEOUT)
            .map_err(|e| e.to_string())
    }
    fn receive(&mut self, bytes: &mut [u8]) -> Result<usize, String> {
        self.handle
            .read_bulk(self.input, bytes, TRANSFER_TIMEOUT)
            .map_err(|e| e.to_string())
    }
    fn release(&self) -> Result<(), String> {
        self.handle
            .release_interface(self.interface)
            .map_err(|e| e.to_string())
    }
    fn claim(&self) -> Result<(), String> {
        self.handle
            .claim_interface(self.interface)
            .map_err(|e| format!("RockUSB 接口不可独占：{e}"))
    }
}

impl Loader {
    fn new(io: impl Bulk + 'static, access: Access) -> Self {
        Self {
            io: Box::new(io),
            tag: rand::random(),
            access,
            failed: false,
        }
    }
    fn read_only(&self) -> bool {
        self.access == Access::ReadOnly
    }
    fn open_usb(key: &str, pid: u16, access: Access) -> Result<Self, String> {
        for device in rusb::devices().map_err(|e| e.to_string())?.iter() {
            let Ok(desc) = device.device_descriptor() else {
                continue;
            };
            if desc.vendor_id() != 0x2207 || desc.product_id() != pid {
                continue;
            }
            let ports = device.port_numbers().unwrap_or_default();
            if ports.is_empty()
                || format!(
                    "{}:{}",
                    device.bus_number(),
                    ports
                        .iter()
                        .map(u8::to_string)
                        .collect::<Vec<_>>()
                        .join(".")
                ) != key
            {
                continue;
            }
            let config = device
                .active_config_descriptor()
                .map_err(|e| e.to_string())?;
            for iface in config.interfaces().flat_map(|i| i.descriptors()) {
                if (
                    iface.class_code(),
                    iface.sub_class_code(),
                    iface.protocol_code(),
                    iface.setting_number(),
                ) != (0xff, 6, 5, 0)
                {
                    continue;
                }
                let bulk = |direction| {
                    iface
                        .endpoint_descriptors()
                        .find(|ep| {
                            ep.transfer_type() == TransferType::Bulk && ep.direction() == direction
                        })
                        .map(|ep| ep.address())
                };
                if let (Some(input), Some(output)) = (bulk(Direction::In), bulk(Direction::Out)) {
                    // bcdUSB is NOT a mode detector. Never extend legacy erase/write
                    // permission to devices that were only admitted for probing.
                    let access = if desc.usb_version().sub_minor() & 1 == 0 {
                        if access == Access::Maintenance {
                            return Err("未确认 Loader，不允许擦除".into());
                        }
                        Access::ReadOnly
                    } else {
                        access
                    };
                    return Ok(Self::new(
                        Usb {
                            handle: device
                                .open()
                                .map_err(|e| format!("无法打开所选 Loader：{e}"))?,
                            interface: iface.interface_number(),
                            input,
                            output,
                        },
                        access,
                    ));
                }
            }
        }
        Err("未找到所选 RockUSB Loader 接口，请检查连接和驱动。".into())
    }

    // RockUSB CBW/CSW framing, as in Rockchip rkdeveloptool and OpenRockCLI rock.c.
    fn command(
        &mut self,
        opcode: u8,
        start: u32,
        count: u16,
        data: &mut [u8],
    ) -> Result<(), String> {
        if self.failed {
            return Err("ROCKUSB_DISCONNECTED · 原会话已失效，请重新读取分区".into());
        }
        // No arbitrary opcode, control transfer, switching storage, reset or download.
        let allowed = match opcode {
            0x00 => data.is_empty(),
            0x2b => data.len() == 4,
            0x1a => data.len() == 11,
            0xaa => data.len() == 8,
            0x14 => self.access != Access::Maintenance,
            0x15 => self.access == Access::Partitions,
            0x25 => self.access == Access::Maintenance && data.is_empty() && count > 0,
            _ => false,
        };
        if !allowed || (!matches!(opcode, 0x14 | 0x15 | 0x25) && (start != 0 || count != 0)) {
            return Err(READ_ONLY_ERROR.into());
        }
        let write = opcode == 0x15;
        if matches!(opcode, 0x14 | 0x15) {
            let end = u64::from(start) + u64::from(count);
            if count == 0
                || data.len() != usize::from(count) * 512
                || (write
                    && !((start >= 65536 && end <= 196608) || (start >= 262144 && end <= 4456448)))
            {
                return Err("UNSUPPORTED_RANGE_WRITE".into());
            }
        }
        self.tag = self.tag.wrapping_add(1);
        let mut cbw = [0u8; 31];
        cbw[..4].copy_from_slice(b"USBC");
        cbw[4..8].copy_from_slice(&self.tag.to_le_bytes());
        cbw[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
        cbw[12] = if opcode == 0x25 || write { 0 } else { 0x80 };
        cbw[14] = if matches!(opcode, 0x14 | 0x15 | 0x25) {
            10
        } else {
            6
        };
        cbw[15] = opcode;
        cbw[17..21].copy_from_slice(&start.to_be_bytes());
        cbw[22..24].copy_from_slice(&count.to_be_bytes());
        // The first failed transfer poisons this handle. Never resync or reopen
        // against a re-enumerated device, even at the same physical port.
        self.failed = true;
        let io = |e: String| format!("RockUSB 0x{opcode:02X} 通信失败，原会话已失效：{e}");
        if self.io.send(&cbw).map_err(io)? != cbw.len() {
            return Err("RockUSB 命令发送不完整".into());
        }
        if opcode == 0x1a {
            // READ_FLASH_INFO declares 11 bytes but some Loaders return a padded sector.
            let mut reply = [0; 512];
            let n = self.io.receive(&mut reply).map_err(io)?;
            if !(11..=512).contains(&n) {
                return Err(format!("RockUSB FlashInfo 响应长度异常 {n}"));
            }
            data.copy_from_slice(&reply[..11]);
        } else if !data.is_empty() {
            let n = if write {
                self.io.send(data)
            } else {
                self.io.receive(data)
            }
            .map_err(io)?;
            if n != data.len() {
                return Err(format!(
                    "RockUSB 0x{opcode:02X} 传输不完整 {n}/{}",
                    data.len()
                ));
            }
        }
        let mut status = [0; 13];
        if self.io.receive(&mut status).map_err(io)? != status.len()
            || !valid_response(&status, &cbw)
        {
            return Err(format!(
                "设备未完整确认 RockUSB 命令 0x{opcode:02X}，状态 {}，CSW residue 0x{:08X}",
                status[12],
                u32::from_le_bytes(status[8..12].try_into().unwrap())
            ));
        }
        self.failed = false;
        Ok(())
    }

    fn handshake(&mut self) -> Result<u32, String> {
        self.command(0, 0, 0, &mut []).map_err(|e| {
            format!("ROCKUSB_NOT_READY · 无法确认 Loader 就绪（可能处于 Maskrom）。{e}")
        })?;
        let sectors = self
            .sectors()
            .map_err(|e| format!("ROCKUSB_MEDIA · 无法确认 Loader 的 eMMC 用户区。{e}"))?;
        let mut cap = [0; 8];
        self.command(0xaa, 0, 0, &mut cap).map_err(|e| {
            format!("ROCKUSB_CAPABILITY_UNKNOWN · 无法确认 Loader 的 Read LBA 能力。{e}")
        })?;
        if cap.iter().all(|&v| v == 0xcc) || cap.iter().all(|&v| v == 0xff) {
            return Err("ROCKUSB_CAPABILITY_UNKNOWN · Loader 能力响应无效".into());
        }
        if cap[0] & 0x08 == 0 {
            return Err(format!("ROCKUSB_READ_LBA_DISABLED · Loader 已就绪，eMMC {sectors} 扇区，Read LBA 未启用（能力字节 {:02X} {:02X}）。请使用允许完整用户区回读的 RK3576 Loader。", cap[0], cap[1]));
        }
        Ok(sectors)
    }

    fn sectors(&mut self) -> Result<u32, String> {
        let mut medium = [0; 4];
        self.command(0x2b, 0, 0, &mut medium)?;
        if u32::from_le_bytes(medium) != 2 {
            return Err("当前 Loader 报告的存储介质不是 eMMC。".into());
        }
        let mut info = [0; 11];
        self.command(0x1a, 0, 0, &mut info)?;
        let sectors = u32::from_le_bytes(info[..4].try_into().unwrap());
        if sectors == 0 || sectors == u32::MAX {
            return Err("设备没有返回有效的 eMMC 用户区容量。".into());
        }
        Ok(sectors)
    }
}

fn valid_response(status: &[u8; 13], cbw: &[u8; 31]) -> bool {
    if &status[..4] != b"USBS" || status[4..8] != cbw[4..8] || status[12] != 0 {
        return false;
    }
    // Rockchip U-Boot, drivers/usb/gadget/f_rockusb.c:rkusb_do_test_unit_ready
    // encodes the transfer exponent (6 << 24) in dCSWDataResidue. Only accept
    // that exact value for our no-data IN, LUN 0, six-byte TEST_UNIT_READY
    // with zero subcode/arguments. Every data command still requires zero.
    let residue = u32::from_le_bytes(status[8..12].try_into().unwrap());
    residue == 0
        || (residue == 0x0600_0000
            && cbw[8..12] == [0; 4]
            && cbw[12..15] == [0x80, 0, 6]
            && cbw[15..] == [0; 16])
}

fn erase_range(
    sectors: u32,
    mut erase: impl FnMut(u32, u16) -> Result<(), String>,
) -> Result<u64, String> {
    let mut start = 0;
    while start < sectors {
        let count = (sectors - start).min(CHUNK_SECTORS) as u16;
        erase(start, count)
            .map_err(|e| format!("擦除在扇区 {start} 处中断，用户区可能已部分擦除：{e}"))?;
        start += u32::from(count);
    }
    Ok(u64::from(start) * 512)
}

struct Pending {
    token: String,
    created: Instant,
    loader: Loader,
    sectors: u32,
    key: String,
}
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

#[derive(Serialize)]
pub struct Preview {
    token: String,
    bytes: u64,
}

#[tauri::command]
pub async fn imager_emmc_prepare(app: AppHandle, key: String, pid: u16) -> Result<Preview, String> {
    if A1_READ_ONLY_BUILD {
        return Err(READ_ONLY_ERROR.into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = app
            .state::<crate::hardware_safety::HardwareSafetyState>()
            .try_begin("Imager", "检查 eMMC", key.clone())?;
        crate::flash_owner::check_start("openrockcli")?;
        let mut loader = Loader::open_usb(&key, pid, Access::Maintenance)?;
        loader.io.claim()?;
        let sectors = loader.sectors()?;
        loader.io.release()?;
        let token = format!("{:032x}", rand::random::<u128>());
        *PENDING.lock().map_err(|e| e.to_string())? = Some(Pending {
            token: token.clone(),
            created: Instant::now(),
            loader,
            sectors,
            key,
        });
        let expiry = token.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(CONFIRM_WINDOW).await;
            let _ = imager_emmc_cancel(expiry);
        });
        Ok(Preview {
            token,
            bytes: u64::from(sectors) * 512,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn imager_emmc_cancel(token: String) -> Result<(), String> {
    let mut pending = PENDING.lock().map_err(|e| e.to_string())?;
    if pending.as_ref().is_some_and(|p| p.token == token) {
        pending.take();
    }
    Ok(())
}

#[tauri::command]
pub async fn imager_emmc_erase(app: AppHandle, token: String) -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut pending = PENDING.lock().map_err(|e| e.to_string())?;
        if !pending
            .as_ref()
            .is_some_and(|p| p.token == token && p.created.elapsed() < CONFIRM_WINDOW)
        {
            return Err("确认已失效，请重新检查设备。".into());
        }
        let mut target = pending.take().unwrap();
        drop(pending);
        let _guard = app
            .state::<crate::hardware_safety::HardwareSafetyState>()
            .try_begin("Imager", "擦除 eMMC 用户区", target.key)?;
        crate::flash_owner::check_start("openrockcli")?;
        target.loader.io.claim()?;
        if target.loader.sectors()? != target.sectors {
            return Err("设备容量已改变，请重新检查。".into());
        }
        let mut last_update = Instant::now();
        erase_range(target.sectors, |sector, n| {
            target.loader.command(0x25, sector, n, &mut [])?;
            let done = sector + u32::from(n);
            if done == target.sectors || last_update.elapsed() >= Duration::from_millis(350) {
                let _ = app.emit("imager-emmc-progress", u64::from(done) * 512);
                last_update = Instant::now();
            }
            Ok(())
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_user_sectors_including_tail_are_erased_exactly_once() {
        let mut calls = Vec::new();
        assert_eq!(
            erase_range(32769, |s, n| {
                calls.push((s, n));
                Ok(())
            })
            .unwrap(),
            32769 * 512
        );
        assert_eq!(calls, [(0, 16384), (16384, 16384), (32768, 1)]);
    }
    #[test]
    fn failed_chunk_is_never_retried_or_skipped() {
        let mut calls = 0;
        assert!(erase_range(32769, |s, _| {
            calls += 1;
            if s == 16384 {
                Err("断开".into())
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .contains("16384"));
        assert_eq!(calls, 2);
    }
    #[test]
    fn device_must_acknowledge_the_complete_matching_command() {
        let mut cbw = [0; 31];
        cbw[..4].copy_from_slice(b"USBC");
        cbw[4] = 1;
        cbw[12] = 0x80;
        cbw[14] = 6;
        let mut status = *b"USBS\x01\0\0\0\0\0\0\0\0";
        for residue in [0u32, 0x0600_0000] {
            status[8..12].copy_from_slice(&residue.to_le_bytes());
            assert!(valid_response(&status, &cbw));
            for i in 0..13 {
                let mut wrong = status;
                wrong[i] ^= 1;
                assert!(!valid_response(&wrong, &cbw), "CSW byte {i}");
            }
        }
        for i in 8..31 {
            let mut other = cbw;
            other[i] ^= 1;
            assert!(!valid_response(&status, &other), "CBW byte {i}");
        }
        for residue in [6u32, 0x0300_0000, 0x0a00_0000, u32::MAX] {
            status[8..12].copy_from_slice(&residue.to_le_bytes());
            assert!(!valid_response(&status, &cbw));
        }
    }
}
