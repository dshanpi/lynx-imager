//! rockusb.sys uses the USB device interface and two named bulk pipes.
//! Keep all handles until the partition session is dropped. Never launch a
//! sidecar, detach the driver or look up a replacement path during a transfer.
use super::{Bulk, TRANSFER_TIMEOUT};
use anyhow::{ensure, Context, Result};
use std::{
    fs::{File, OpenOptions},
    mem::{offset_of, size_of},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};
use windows::{
    core::{HRESULT, PCWSTR},
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Usb::GUID_DEVINTERFACE_USB_DEVICE},
        Foundation::{ERROR_IO_PENDING, ERROR_NO_MORE_ITEMS, HANDLE},
        Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_OVERLAPPED},
        System::IO::{CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED},
    },
};

struct Devices(HDEVINFO);
impl Drop for Devices {
    fn drop(&mut self) {
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

fn property(
    set: &Devices,
    info: &SP_DEVINFO_DATA,
    id: SETUP_DI_REGISTRY_PROPERTY,
) -> Result<Vec<String>> {
    let mut buf = [0u8; 8192];
    let mut used = 0;
    unsafe {
        SetupDiGetDeviceRegistryPropertyW(set.0, info, id, None, Some(&mut buf), Some(&mut used))?;
    }
    ensure!(
        used % 2 == 0 && used as usize <= buf.len(),
        "Windows USB 属性无效"
    );
    let words: Vec<_> = buf[..used as usize]
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    words
        .split(|&c| c == 0)
        .filter(|p| !p.is_empty())
        .map(|s| Ok(String::from_utf16(s)?.to_ascii_lowercase()))
        .collect()
}

fn interface(physical: &str) -> Result<Option<String>> {
    let guid = GUID_DEVINTERFACE_USB_DEVICE;
    let set = Devices(unsafe {
        SetupDiGetClassDevsW(
            Some(&guid),
            PCWSTR::null(),
            None,
            DIGCF_DEVICEINTERFACE | DIGCF_PRESENT,
        )?
    });
    let mut found = None;
    for i in 0.. {
        let mut item = SP_DEVICE_INTERFACE_DATA {
            cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        if let Err(e) = unsafe { SetupDiEnumDeviceInterfaces(set.0, None, &guid, i, &mut item) } {
            if e.code() == HRESULT::from_win32(ERROR_NO_MORE_ITEMS.0) {
                break;
            }
            return Err(e.into());
        }
        // DWORD alignment plus trailing UTF-16 storage for the variable-sized path.
        let mut storage = [0u32; 2048];
        let detail = storage
            .as_mut_ptr()
            .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        let mut dev = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        let mut used = 0;
        unsafe {
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &item,
                Some(detail),
                size_of_val(&storage) as u32,
                Some(&mut used),
                Some(&mut dev),
            )?;
        }
        let offset = offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath);
        ensure!(
            (offset + 2..=size_of_val(&storage)).contains(&(used as usize)),
            "Windows USB 接口路径无效"
        );
        let words = unsafe {
            std::slice::from_raw_parts(
                storage.as_ptr().cast::<u8>().add(offset).cast::<u16>(),
                (used as usize - offset) / 2,
            )
        };
        let path = String::from_utf16(
            &words[..words
                .iter()
                .position(|&v| v == 0)
                .context("USB 接口路径未终止")?],
        )?;
        if !path
            .to_ascii_lowercase()
            .starts_with(r"\\?\usb#vid_2207&pid_350e#")
        {
            continue;
        }
        ensure!(found.is_none(), "多个 RK3576 USB 设备接口，拒绝打开");
        let locations = property(&set, &dev, SPDRP_LOCATION_PATHS)?;
        ensure!(
            locations
                .iter()
                .any(|p| physical.strip_prefix("location:") == Some(p.as_str())),
            "RockUSB 接口不属于已核对的物理端口 {physical}"
        );
        let service = property(&set, &dev, SPDRP_SERVICE)?;
        found = Some((path, service));
    }
    let (path, service) = found.context("找不到当前 RK3576 USB 设备接口，请重新检测")?;
    Ok((service.first().map(String::as_str) == Some("rockusb")).then_some(path))
}

pub(super) struct Native {
    input: File,
    output: File,
    _control: File,
}

impl Native {
    pub(super) fn open(physical: &str) -> Result<Option<Self>> {
        let Some(path) = interface(physical)? else {
            return Ok(None);
        };
        let open = |suffix: &str, read, write| {
            OpenOptions::new()
                .read(read)
                .write(write)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .open(format!("{path}{suffix}"))
                .with_context(|| {
                    format!("无法独占 RockUSB {physical} {suffix}，请关闭其他烧录工具并重新检测")
                })
        };
        let control = open("", true, true)?;
        let input = open(r"\PIPE00", true, false)?;
        let output = open(r"\PIPE01", false, true)?;
        ensure!(
            interface(physical)?.as_ref() == Some(&path),
            "RockUSB 设备在独占期间改变"
        );
        Ok(Some(Self {
            input,
            output,
            _control: control,
        }))
    }
}

// One pending request per exclusively owned handle. GetOverlappedResultEx
// waits on that handle. On timeout, cancel and drain before releasing the
// OVERLAPPED or its borrowed buffer, even if the device was unplugged.
fn transfer(
    file: &File,
    start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> windows::core::Result<()>,
) -> Result<usize, String> {
    let handle = HANDLE(file.as_raw_handle());
    let mut ov = OVERLAPPED::default();
    if let Err(e) = start(handle, &mut ov) {
        if e.code() != HRESULT::from_win32(ERROR_IO_PENDING.0) {
            return Err(e.to_string());
        }
    }
    let mut n = 0;
    unsafe {
        if let Err(e) = GetOverlappedResultEx(
            handle,
            &ov,
            &mut n,
            TRANSFER_TIMEOUT.as_millis() as u32,
            false,
        ) {
            let _ = CancelIoEx(handle, Some(&ov));
            let _ = GetOverlappedResult(handle, &ov, &mut n, true);
            return Err(format!("RockUSB 超时或连接失效：{e}"));
        }
    }
    Ok(n as usize)
}

impl Bulk for Native {
    fn name(&self) -> &'static str {
        "windows-rockusb"
    }
    fn send(&mut self, bytes: &[u8]) -> Result<usize, String> {
        // Only the 31-byte IN command header is permitted on PIPE01, never a payload.
        if bytes.len() != 31
            || &bytes[..4] != b"USBC"
            || bytes[12] != 0x80
            || !matches!(bytes[15], 0x00 | 0x2b | 0x1a | 0xaa | 0x14)
        {
            return Err(super::READ_ONLY_ERROR.into());
        }
        transfer(&self.output, |h, ov| unsafe {
            WriteFile(h, Some(bytes), None, Some(ov))
        })
    }
    fn receive(&mut self, bytes: &mut [u8]) -> Result<usize, String> {
        transfer(&self.input, |h, ov| unsafe {
            ReadFile(h, Some(bytes), None, Some(ov))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise real overlapped Windows handles using only temporary ordinary
    // files. This test deliberately cannot open any USB device path.
    #[test]
    fn native_only_sends_read_headers_and_keeps_exclusive_handles() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let input = dir.path().join("test-in");
        let output = dir.path().join("test-out");
        std::fs::write(&input, b"test")?;
        let mut pipes = Native {
            input: OpenOptions::new()
                .read(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .open(&input)?,
            output: OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .open(&output)?,
            _control: tempfile::tempfile()?,
        };
        assert!(File::open(&input).is_err());
        assert!(File::open(&output).is_err());
        let mut h = [0; 31];
        h[..4].copy_from_slice(b"USBC");
        h[12] = 0x80;
        for op in [0x15, 0x25, 0xff] {
            h[15] = op;
            assert!(pipes.send(&h).is_err());
        }
        assert!(pipes.send(&[0; 512]).is_err());
        h[15] = 0x14;
        assert_eq!(pipes.send(&h).unwrap(), 31);
        let mut bytes = [0; 4];
        assert_eq!(pipes.receive(&mut bytes).unwrap(), 4);
        assert_eq!(&bytes, b"test");
        drop(pipes);
        assert_eq!(std::fs::read(output)?, h);
        Ok(())
    }
}
