use std::collections::BTreeSet;

#[cfg(not(windows))]
fn bus_path(d: &rusb::Device<rusb::GlobalContext>) -> Option<String> {
    let ports = d.port_numbers().ok()?;
    let chain = ports
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(".");
    (!chain.is_empty()).then(|| format!("{}:{chain}", d.bus_number()))
}

// Count connected USB endpoints independently of their current flashing protocol.
pub(super) fn present() -> Result<BTreeSet<String>, String> {
    let mut paths = BTreeSet::new();
    #[cfg(not(windows))]
    for d in rusb::devices().map_err(super::err)?.iter() {
        if let Some(path) = bus_path(&d) {
            paths.insert(format!("location:libusb:{path}"));
            paths.insert(path);
        }
    }
    #[cfg(windows)]
    windows_locations(&mut paths)?;
    Ok(paths)
}

#[cfg(windows)]
fn windows_locations(paths: &mut BTreeSet<String>) -> Result<(), String> {
    for (_, path) in inventory(None)? {
        paths.insert(path);
    }
    Ok(())
}
#[cfg(windows)]
fn inventory(serial: Option<&str>) -> Result<BTreeSet<(String, String)>, String> {
    let mut inventory = BTreeSet::new();
    visit_windows(serial, false, |hw, paths, _| {
        inventory.extend(paths.into_iter().map(|p| (hw.to_owned(), p)));
    })?;
    Ok(inventory)
}

#[cfg(windows)]
fn visit_windows(
    serial: Option<&str>,
    check_storage: bool,
    mut visit: impl FnMut(&str, Vec<String>, bool),
) -> Result<(), String> {
    use windows::{
        core::{w, HRESULT},
        Win32::{Devices::DeviceAndDriverInstallation::*, Foundation::ERROR_NO_MORE_ITEMS},
    };
    struct Devices(HDEVINFO);
    impl Drop for Devices {
        fn drop(&mut self) {
            unsafe {
                let _ = SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }
    let set = Devices(
        unsafe {
            SetupDiGetClassDevsW(
                None,
                w!("USB"),
                None,
                if serial.is_some() {
                    DIGCF_ALLCLASSES
                } else {
                    DIGCF_PRESENT | DIGCF_ALLCLASSES
                },
            )
        }
        .map_err(super::err)?,
    );
    let mut data = SP_DEVINFO_DATA {
        cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    };
    for index in 0.. {
        if let Err(e) = unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut data) } {
            if e.code() == HRESULT::from_win32(ERROR_NO_MORE_ITEMS.0) {
                break;
            }
            return Err(e.to_string());
        }
        if let Some(serial) = serial {
            let mut id = [0u16; 512];
            if unsafe { SetupDiGetDeviceInstanceIdW(set.0, &data, Some(&mut id), None) }.is_err() {
                continue;
            }
            let len = id.iter().position(|c| *c == 0).unwrap_or(id.len());
            let instance = String::from_utf16_lossy(&id[..len]);
            if !instance
                .rsplit('\\')
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case(serial))
            {
                continue;
            }
        }
        let mut buffer = [0u8; 8192];
        let mut size = 0;
        if unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set.0,
                &data,
                SPDRP_HARDWAREID,
                None,
                Some(&mut buffer),
                Some(&mut size),
            )
        }
        .is_err()
        {
            continue;
        }
        let hw: Vec<u16> = buffer[..size as usize]
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .take_while(|v| *v != 0)
            .collect();
        let hw = String::from_utf16_lossy(&hw).to_ascii_lowercase();
        if unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set.0,
                &data,
                SPDRP_LOCATION_PATHS,
                None,
                Some(&mut buffer),
                Some(&mut size),
            )
        }
        .is_ok()
        {
            let words = buffer[..size as usize]
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect::<Vec<_>>();
            let mut paths = Vec::new();
            for path in words.split(|c| *c == 0).filter(|p| !p.is_empty()) {
                let path = String::from_utf16_lossy(path).to_ascii_lowercase();
                if path.ends_with(')') && path.contains("#usb(") && !path.contains("#usbmi(") {
                    paths.push(format!("location:{path}"));
                }
            }
            if !paths.is_empty() {
                let storage = check_storage
                    && unsafe {
                        SetupDiGetDeviceRegistryPropertyW(
                            set.0,
                            &data,
                            SPDRP_COMPATIBLEIDS,
                            None,
                            Some(&mut buffer),
                            Some(&mut size),
                        )
                    }
                    .is_ok()
                    && {
                        let ids: Vec<_> = buffer[..size as usize]
                            .chunks_exact(2)
                            .map(|p| u16::from_le_bytes([p[0], p[1]]))
                            .collect();
                        String::from_utf16_lossy(&ids)
                            .to_ascii_lowercase()
                            .contains("usb\\class_08")
                    };
                visit(&hw, paths, storage);
            }
        }
    }
    Ok(())
}

pub(super) struct DetectedPort {
    pub locations: Vec<String>,
    pub vendor: &'static str,
}

// Only inspect OS enumeration metadata. Background status must never claim a USB interface.
pub(super) fn detected_ports(check_storage: bool) -> Result<Vec<DetectedPort>, String> {
    use crate::imager_drivers::download_vendor;
    let mut ports = Vec::new();
    #[cfg(windows)]
    visit_windows(None, check_storage, |hw, locations, storage| {
        let Some((vid, pid)) = hw
            .strip_prefix("usb\\vid_")
            .and_then(|s| s.split_once("&pid_"))
        else {
            return;
        };
        if hw.contains("&mi_") {
            return;
        }
        let Some(pid) = pid.get(..4) else {
            return;
        };
        if let Some(vendor) = download_vendor(&format!("{vid}:{pid}")).or(storage.then_some("card"))
        {
            ports.push(DetectedPort { locations, vendor });
        }
    })?;
    #[cfg(not(windows))]
    for d in rusb::devices().map_err(super::err)?.iter() {
        let (Ok(desc), Some(path)) = (d.device_descriptor(), bus_path(&d)) else {
            continue;
        };
        let id = format!("{:04x}:{:04x}", desc.vendor_id(), desc.product_id());
        let vendor = download_vendor(&id).or_else(|| {
            (check_storage
                && (desc.class_code() == 8
                    || d.config_descriptor(0).is_ok_and(|config| {
                        config
                            .interfaces()
                            .any(|i| i.descriptors().any(|alt| alt.class_code() == 8))
                    })))
            .then_some("card")
        });
        if let Some(vendor) = vendor {
            ports.push(DetectedPort {
                locations: vec![format!("location:libusb:{path}"), path],
                vendor,
            });
        }
    }
    Ok(ports)
}

pub(super) struct Resolver {
    #[cfg(windows)]
    devices: BTreeSet<(String, String)>,
}

pub(super) fn usb_chain(physical: &str) -> Option<Vec<u8>> {
    let (_, hubs) = physical.split_once("#usbroot(")?;
    let (_, ports) = hubs.split_once(")#usb(")?;
    ports
        .strip_suffix(')')?
        .split(")#usb(")
        .map(|port| port.parse::<u8>().ok())
        .collect()
}

#[cfg(windows)]
pub(super) fn historical_uuu(binding: &str, serial: &str) -> Option<String> {
    let (_, compact) = binding.split_once(':')?;
    let paths: BTreeSet<_> = inventory(Some(serial))
        .ok()?
        .into_iter()
        .filter_map(|(_, path)| {
            let chain = usb_chain(&path)?;
            (chain.iter().map(u8::to_string).collect::<String>() == compact).then_some(path)
        })
        .collect();
    (paths.len() == 1).then(|| paths.into_iter().next().unwrap())
}
impl Resolver {
    pub fn for_flasher(&self, kind: &str, key: &str, vid: u16, pid: u16) -> Option<String> {
        if kind != "uuu" {
            return self.resolve(key, vid, pid);
        }
        // UUU joins decimal hub port numbers without separators. Match its exact
        // bus and selector against libusb before resolving the full hub chain.
        let (bus, compact) = key.split_once(':')?;
        let bus = bus.parse::<u8>().ok()?;
        let devices = rusb::devices().ok()?;
        let mut chains = devices
            .iter()
            .filter(|d| d.bus_number() == bus)
            .filter_map(|d| {
                let descriptor = d.device_descriptor().ok()?;
                if (descriptor.vendor_id(), descriptor.product_id()) != (vid, pid) {
                    return None;
                }
                let ports: Vec<_> = d.port_numbers().ok()?.iter().map(u8::to_string).collect();
                (!ports.is_empty() && ports.concat() == compact).then(|| ports.join("."))
            });
        let chain = chains.next()?;
        if chains.next().is_some() {
            return None;
        }
        self.resolve(&format!("{bus}:{chain}"), vid, pid)
    }

    pub fn new() -> Result<Self, String> {
        Ok(Self {
            #[cfg(windows)]
            devices: inventory(None)?,
        })
    }
    pub fn resolve(&self, key: &str, vid: u16, pid: u16) -> Option<String> {
        #[cfg(windows)]
        {
            let id = format!("vid_{vid:04x}&pid_{pid:04x}");
            // OpenRockCLI on Windows reports bus:DEVPKEY_Device_LocationPaths.
            let native = key
                .split_once(':')
                .map(|(_, path)| path.to_ascii_lowercase());
            if let Some(path) = native.filter(|path| path.contains("#usb(")) {
                let key = format!("location:{path}");
                return self
                    .devices
                    .iter()
                    .any(|(hw, path)| hw.contains(&id) && path == &key)
                    .then_some(key);
            }
            let chain = key.rsplit(':').next()?;
            let ports = chain
                .split('.')
                .map(|n| n.parse::<u8>().ok())
                .collect::<Option<Vec<_>>>()?;
            let suffix = ports
                .iter()
                .map(|n| format!("#usb({n})"))
                .collect::<String>();
            let mut matches = self
                .devices
                .iter()
                .filter(|(hw, path)| {
                    hw.contains(&id)
                        && path
                            .split_once("#usb(")
                            .is_some_and(|(_, chain)| suffix.strip_prefix("#usb(") == Some(chain))
                })
                .map(|(_, p)| p)
                .collect::<BTreeSet<_>>()
                .into_iter();
            let path = matches.next()?.clone();
            matches.next().is_none().then_some(path)
        }
        #[cfg(not(windows))]
        {
            let _ = (vid, pid);
            Some(key.to_owned())
        }
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_controllers_and_partial_hub_chains_do_not_match() {
        let hw = "usb\\vid_1234&pid_4567".to_owned();
        let a = "location:pciroot(0)#usbroot(0)#usb(1)#usb(2)";
        let b = "location:pciroot(1)#usbroot(0)#usb(1)#usb(2)";
        let mut r = Resolver {
            devices: BTreeSet::from([(hw.clone(), a.into())]),
        };
        assert_eq!(r.resolve("3:1.2", 0x1234, 0x4567).as_deref(), Some(a));
        assert_eq!(r.resolve("3:2", 0x1234, 0x4567), None);
        r.devices.insert((hw, b.into()));
        assert_eq!(r.resolve("3:1.2", 0x1234, 0x4567), None);
        assert_eq!(
            r.resolve("0:PCIROOT(0)#USBROOT(0)#USB(1)#USB(2)", 0x1234, 0x4567)
                .as_deref(),
            Some(a)
        );
        assert!(r.resolve(a, 0x1234, 0xabcd).is_none());
        assert_eq!(r.resolve(a, 0x1234, 0x4567).as_deref(), Some(a));
    }
}
