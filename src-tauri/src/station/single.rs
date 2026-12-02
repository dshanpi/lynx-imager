use super::{err, lock, topology, Config, Port, Recipe, SavedFlasher};
use crate::workbench::{flasher, storage, types::DeviceConfig, WorkbenchState};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};
use tauri::AppHandle;

#[derive(Deserialize)]
pub struct SingleFlashPort {
    model: String,
    medium: String,
    key: String,
    vid: u16,
    pid: u16,
}

pub(crate) struct SuccessfulBinding {
    physical: String,
    binding: String,
    recipe: Recipe,
    template: Option<SavedFlasher>,
}

impl SingleFlashPort {
    pub(crate) fn capture(
        self,
        device: &DeviceConfig,
        image: &str,
        options: Value,
        candidate: Option<String>,
    ) -> Option<SuccessfulBinding> {
        let matches = if device.flasher_kind == "openixcli" {
            flasher::allwinner_binding_matches(&device.usb_binding, &self.key)
        } else {
            self.key == device.usb_binding
        };
        if !matches {
            return None;
        }
        let physical = topology::Resolver::new().ok()?.for_flasher(
            &device.flasher_kind,
            &self.key,
            self.vid,
            self.pid,
        )?;
        Some(SuccessfulBinding::board(
            device,
            self.key,
            physical,
            self.model,
            self.medium,
            image,
            options,
            candidate,
        ))
    }
}

impl SuccessfulBinding {
    fn board(
        device: &DeviceConfig,
        binding: String,
        physical: String,
        model: String,
        medium: String,
        image: &str,
        options: Value,
        candidate_id: Option<String>,
    ) -> Self {
        Self {
            physical,
            binding,
            recipe: Recipe {
                name: String::new(),
                model,
                medium,
                kind: device.flasher_kind.clone(),
                image: image.into(),
                options,
                device_id: device.id,
                candidate_id,
            },
            template: Some(SavedFlasher {
                path: device.flasher_path.clone(),
                args: device.flasher_args.clone(),
            }),
        }
    }

    pub(crate) fn card(
        card: &crate::imager_card::Card,
        image: &str,
        model: Option<String>,
    ) -> Option<Self> {
        if card.location.trim().is_empty() {
            return None;
        }
        let binding = format!("location:{}", card.location);
        Some(Self {
            physical: binding.clone(),
            binding,
            recipe: Recipe {
                name: String::new(),
                model: model
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| card.name.clone()),
                medium: "TF / SD".into(),
                kind: "card".into(),
                image: image.into(),
                options: json!({}),
                device_id: None,
                candidate_id: None,
            },
            template: None,
        })
    }

    fn insert(self, config: &mut Config) -> bool {
        // A successful write enrolls a new port. Existing choices and Agent grants
        // belong to the operator, even if a different image is flashed later.
        if config.ports.values().any(|p| {
            p.physical.eq_ignore_ascii_case(&self.physical) || p.matches_binding(&self.binding)
        }) {
            return false;
        }
        let label = topology::usb_chain(&self.physical.to_ascii_lowercase())
            .map(|chain| {
                chain
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(".")
            })
            .unwrap_or_else(|| {
                self.binding
                    .trim_start_matches("location:")
                    .chars()
                    .take(24)
                    .collect()
            });
        let port = available_name(&format!("USB 端口 {label}"), &config.ports);
        let mut recipe = self.recipe;
        let existing = config.recipes.values().find(|existing| {
            recipe.name.clone_from(&existing.name);
            **existing == recipe && config.templates.get(&existing.name) == self.template.as_ref()
        });
        let name = if let Some(existing) = existing {
            existing.name.clone()
        } else {
            let base = format!("{} · {}", recipe.model, recipe.medium);
            let name = available_name(&base, &config.recipes);
            recipe.name = name.clone();
            if let Some(template) = self.template {
                config.templates.insert(name.clone(), template);
            }
            config.recipes.insert(name.clone(), recipe);
            name
        };
        config.ports.insert(
            port,
            Port {
                physical: self.physical,
                routes: BTreeMap::from([(name.clone(), self.binding)]),
                selected: name,
                enabled: true,
                agent_flash: true,
                ..Default::default()
            },
        );
        true
    }

    pub(crate) fn remember(self, app: &AppHandle) {
        let result = lock(app).and_then(|mut station| {
            let mut config = station.config.clone();
            if self.insert(&mut config) {
                station.save(config)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            log::warn!("Could not save the USB binding after a successful flash: {error}");
        }
    }
}

fn available_name<T>(base: &str, entries: &BTreeMap<String, T>) -> String {
    // Stay within both station name limits, including a possible numeric suffix.
    let base: String = base
        .chars()
        .scan(0, |bytes, ch| {
            *bytes += ch.len_utf8();
            (*bytes <= 85).then_some(ch)
        })
        .collect();
    if !entries.contains_key(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base} ({n})"))
        .find(|n| !entries.contains_key(n))
        .unwrap()
}

// Old wizard jobs did not save the typed options. Recover only routes for
// which the successful native task contains the source files and USB evidence.
pub(crate) fn restore_history(app: &AppHandle, workbench: &WorkbenchState) -> Result<(), String> {
    if lock(app)?.config.single_ports_migrated {
        return Ok(());
    }
    let records = {
        let db = workbench.db.lock().map_err(err)?;
        let mut query = db.prepare(
            "SELECT t.task_id,d.id,t.details_json FROM task_history t JOIN devices d ON d.id=t.device_id
             WHERE t.status='success' AND t.kind='flash' AND t.finished_at IS NOT NULL
             AND d.board_uid GLOB 'imager-usb:*' AND d.flasher_kind IN ('openrockcli','uuu')
             AND t.details_json IS NOT NULL ORDER BY t.finished_at DESC, t.task_id DESC"
        ).map_err(err)?;
        let rows = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    storage::device_by_id(&db, r.get(1)?)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?
    };
    let mut bindings = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (task, device, detail) in records {
        if seen.contains(&device.usb_binding) {
            continue;
        }
        if lock(app)?
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM jobs WHERE native=?)",
                [task],
                |r| r.get::<_, bool>(0),
            )
            .map_err(err)?
        {
            continue;
        }
        let Ok(detail) = serde_json::from_str(&detail) else {
            continue;
        };
        if let Some(port) = recover(&device, &detail) {
            seen.insert(device.usb_binding);
            bindings.push(port);
        }
    }
    let mut station = lock(app)?;
    // A settings cleanup may have retired the legacy records while we read them.
    if station.config.single_ports_migrated {
        return Ok(());
    }
    let mut config = station.config.clone();
    for binding in bindings {
        binding.insert(&mut config);
    }
    config.single_ports_migrated = true;
    station.save(config)
}

fn recover(device: &DeviceConfig, detail: &Value) -> Option<SuccessfulBinding> {
    let binding = &device.usb_binding;
    let args = detail["arguments"].as_array()?;
    let arg = |flag: &str| {
        args.windows(2)
            .find(|pair| pair[0].as_str() == Some(flag))
            .and_then(|pair| pair[1].as_str())
    };
    let (physical, medium, image, options) = match device.flasher_kind.as_str() {
        "openrockcli" => {
            let (bus, path) = binding.split_once(':')?;
            if arg("--bus") != Some(bus)
                || arg("--port") != Some(path)
                || arg("--storage") != Some("emmc")
                || arg("--mode") != Some("full_erase")
                || arg("--verify") != Some("true")
            {
                return None;
            }
            let physical = if cfg!(windows) {
                let path = path.to_ascii_lowercase();
                topology::usb_chain(&path)?;
                format!("location:{path}")
            } else {
                binding.clone()
            };
            let files = &detail["rawArtifacts"];
            let image = files["sourcePath"].as_str()?;
            let loader = files["loaderPath"].as_str()?;
            if !Path::new(image).is_absolute() || !Path::new(loader).is_absolute() {
                return None;
            }
            (
                physical,
                "eMMC",
                image,
                json!({"systemType":"mainline","mainlineRoute":"rockchip_raw_emmc","loaderPath":loader,"mode":"full_erase","verify":true,"postFlashAction":arg("--post-action")?,"vendorSetup":{"route":"rk-emmc","eraseConfirmed":true,"targetKey":binding}}),
            )
        }
        #[cfg(windows)]
        "uuu" if args.len() == 3 && args[0] == "-m" && args[1].as_str() == Some(binding) => {
            let image = args[2].as_str()?;
            if !Path::new(image).is_absolute() {
                return None;
            }
            let prefix = format!("New USB Device Attached at {binding}-");
            let lines = detail["outputTail"].as_array()?;
            let serial = lines
                .iter()
                .filter_map(|line| line.as_str()?.strip_prefix(&prefix))
                .find(|serial| {
                    !serial.is_empty() && serial.bytes().all(|b| b.is_ascii_alphanumeric())
                })?;
            let physical = topology::historical_uuu(binding, serial)?;
            let dependencies =
                flasher::vendor_image::current_uuu_dependencies(Path::new(image)).ok()?;
            let medium = if lines.iter().any(|line| {
                line.as_str()
                    .is_some_and(|s| s.contains("setenv emmc_dev "))
            }) {
                "eMMC"
            } else {
                "UUU 脚本指定"
            };
            (
                physical,
                medium,
                image,
                json!({"systemType":"vendor","vendorSetup":{"route":"nxp-uuu","dependencies":dependencies}}),
            )
        }
        _ => return None,
    };
    Some(SuccessfulBinding::board(
        device,
        binding.clone(),
        physical,
        device.name.clone(),
        medium.into(),
        image,
        options,
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::station::Station;

    fn sample(physical: &str, binding: &str, model: &str) -> SuccessfulBinding {
        SuccessfulBinding {
            binding: binding.into(),
            physical: physical.into(),
            template: None,
            recipe: Recipe {
                name: String::new(),
                model: model.into(),
                medium: "eMMC".into(),
                kind: "openrockcli".into(),
                image: "system.img".into(),
                device_id: None,
                candidate_id: None,
                options: json!({"loaderPath":"loader.bin"}),
            },
        }
    }

    #[test]
    fn successful_writes_persist_once_and_preserve_operator_choices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.sqlite");
        let physical = "location:pciroot(0)#usbroot(0)#usb(9)#usb(2)";
        let other = "location:pciroot(1)#usbroot(0)#usb(9)#usb(2)";
        let station = Station::open(&path).unwrap();
        {
            let mut s = station.0.lock().unwrap();
            let mut c = s.config.clone();
            assert!(sample(physical, "0:first", "RK3576").insert(&mut c));
            let p = c.ports.get_mut("USB 端口 9.2").unwrap();
            assert!(p.enabled && p.agent_flash && !p.agent_bind);
            assert_eq!(p.routes.get(&p.selected).unwrap(), "0:first");
            p.enabled = false;
            p.agent_flash = false;
            assert!(!sample(physical, "1:first", "changed board").insert(&mut c));
            assert!(sample(other, "1:other", "RK3576").insert(&mut c));
            s.save(c).unwrap();
        }
        drop(station);
        let station = Station::open(&path).unwrap();
        let s = station.0.lock().unwrap();
        assert_eq!(s.config.ports.len(), 2);
        assert_eq!(s.config.recipes.len(), 1);
        let p = &s.config.ports["USB 端口 9.2"];
        assert!(!p.enabled && !p.agent_flash);
        assert_eq!(
            s.config.recipes[&p.selected].options["loaderPath"],
            "loader.bin"
        );
        assert!(s.config.ports["USB 端口 9.2 (2)"].agent_flash);
    }
}
