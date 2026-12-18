use super::{err, lock, topology, Config, Port, Recipe, SavedFlasher, Station};
use crate::workbench::{flasher, storage, types::DeviceConfig, WorkbenchState};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};
use tauri::AppHandle;

#[derive(Deserialize)]
pub struct SingleFlashPort {
    model: String,
    #[serde(default, rename = "chipModel")]
    chip_model: Option<String>,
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
        let physical = topology::Resolver::new()
            .ok()
            .and_then(|resolver| {
                resolver.for_flasher(&device.flasher_kind, &self.key, self.vid, self.pid)
            })
            .unwrap_or_default();
        let mut captured = SuccessfulBinding::board(
            device,
            self.key,
            physical,
            self.model,
            self.medium,
            image,
            options,
            candidate,
        );
        captured.recipe.chip_model = self.chip_model.filter(|model| !model.trim().is_empty());
        Some(captured)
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
                chip_model: None,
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
                chip_model: None,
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

    fn insert(self, config: &mut Config, source: PortEvidence) -> bool {
        let usb = self.recipe.kind != "card";
        let (name, saved) = save_recipe(config, self.recipe, self.template, source);
        let first_usb_use = usb && config.wizard_usb_recipes.insert(name.clone());
        let linked = record_port(config, &name, &self.physical, &self.binding, source);
        saved || first_usb_use || linked
    }

    pub(crate) fn remember(self, app: &AppHandle) {
        let result = lock(app).and_then(|mut station| {
            let mut config = station.config.clone();
            if self.insert(&mut config, PortEvidence::LiveFlash) {
                associate_pending(&mut config);
                station.save(config)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            log::warn!("Could not save the USB binding after a successful flash: {error}");
        }
    }
}

impl Recipe {
    pub(super) fn platform_model(&self) -> Option<&str> {
        if let Some(chip) = self
            .chip_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(chip);
        }
        // Older configurations stored only a board name. Resolve exact catalog entries;
        // arbitrary user labels contain no reliable evidence of the SoC.
        static LEGACY_MODELS: std::sync::LazyLock<BTreeMap<String, String>> =
            std::sync::LazyLock::new(|| {
                #[derive(Deserialize)]
                struct Catalog {
                    families: BTreeMap<String, BTreeMap<String, String>>,
                    aliases: BTreeMap<String, Vec<String>>,
                }
                let catalog: Catalog = serde_json::from_str(include_str!(
                    "../../../src/Components/Imager/chipPlatforms.json"
                ))
                .expect("chip platform catalog");
                let mut lookup = BTreeMap::new();
                for family in catalog.families.values().flat_map(|vendor| vendor.values()) {
                    for chip in family.split_whitespace() {
                        lookup.insert(chip.to_ascii_lowercase(), chip.to_owned());
                    }
                }
                for (chip, aliases) in catalog.aliases {
                    for alias in aliases {
                        lookup.insert(alias.to_ascii_lowercase(), chip.clone());
                    }
                }
                lookup
            });
        LEGACY_MODELS
            .get(&self.model.trim().to_ascii_lowercase())
            .map(String::as_str)
    }

    fn same_usb_platform(&self, other: &Self) -> bool {
        self.kind != "card"
            && self.kind == other.kind
            && matches!((self.platform_model(), other.platform_model()),
                (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
    }
}

#[derive(Copy, Clone, PartialEq)]
pub(super) enum PortEvidence {
    LiveFlash,
    LegacyFlash,
    SavedObservation,
}

pub(super) fn record_port(
    config: &mut Config,
    name: &str,
    physical: &str,
    binding: &str,
    source: PortEvidence,
) -> bool {
    let Some(recipe) = config.recipes.get(name) else {
        return false;
    };
    // Native selectors can repeat across controllers. Never attach a recipe
    // to another physical socket on the strength of a selector alone.
    if physical.is_empty()
        || binding.is_empty()
        || config
            .ports
            .values()
            .any(|p| !p.physical.eq_ignore_ascii_case(physical) && p.matches_binding(binding))
    {
        return false;
    }
    if let Some(port) = config
        .ports
        .values_mut()
        .find(|p| p.physical.eq_ignore_ascii_case(physical))
    {
        let same_chip = port
            .routes
            .keys()
            .chain(port.observed_routes.keys().filter(|n| {
                // Reopening the application is not evidence of a second successful write.
                source == PortEvidence::LiveFlash || n.as_str() != name
            }))
            .filter_map(|n| config.recipes.get(n))
            .any(|bound| recipe.same_usb_platform(bound));
        if same_chip {
            let pending = port.observed_routes.remove(name).is_some();
            if port.routes.get(name).is_some_and(|key| key == binding) {
                return pending;
            }
            port.routes.insert(name.to_owned(), binding.to_owned());
            return true;
        }
        if port.routes.contains_key(name)
            || port
                .observed_routes
                .get(name)
                .is_some_and(|key| key == binding)
        {
            return false;
        }
        port.observed_routes
            .insert(name.to_owned(), binding.to_owned());
        return true;
    }
    // Replaying history may restore profiles, but must not recreate a port the operator removed.
    if source == PortEvidence::SavedObservation {
        return false;
    }
    let label = topology::usb_chain(&physical.to_ascii_lowercase())
        .map(|chain| {
            chain
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(".")
        })
        .unwrap_or_else(|| {
            binding
                .trim_start_matches("location:")
                .chars()
                .take(24)
                .collect()
        });
    let port = available_name(&format!("USB 端口 {label}"), &config.ports);
    config.ports.insert(
        port,
        Port {
            physical: physical.to_owned(),
            routes: BTreeMap::from([(name.to_owned(), binding.to_owned())]),
            selected: name.to_owned(),
            enabled: true,
            agent_flash: recipe.kind == "card",
            ..Default::default()
        },
    );
    true
}

pub(super) fn associate_pending(config: &mut Config) -> bool {
    let pending: Vec<_> = config
        .ports
        .values()
        .flat_map(|port| {
            port.observed_routes
                .iter()
                .map(|(name, binding)| (name.clone(), port.physical.clone(), binding.clone()))
        })
        .collect();
    let mut changed = false;
    for (name, physical, binding) in pending {
        changed |= record_port(
            config,
            &name,
            &physical,
            &binding,
            PortEvidence::SavedObservation,
        );
    }
    changed
}

fn save_recipe(
    config: &mut Config,
    mut recipe: Recipe,
    template: Option<SavedFlasher>,
    source: PortEvidence,
) -> (String, bool) {
    let matched = config.recipes.values().find(|existing| {
        let exact_selection = existing.image == recipe.image
            && existing.device_id == recipe.device_id
            && existing.options == recipe.options;
        config.templates.get(&existing.name) == template.as_ref()
            && existing.same_flash_settings(&recipe)
            && (config.automatic_recipe(existing) || exact_selection)
    }).map(|r| r.name.clone());
    if let Some(name) = matched {
        let stored = config.recipes.get_mut(&name).expect("matched recipe");
        let enriched = stored.chip_model.is_none() && recipe.chip_model.is_some();
        let mut changed = enriched;
        if source == PortEvidence::LiveFlash && stored.candidate_id.is_none() {
            changed |= stored.use_successful_image(&recipe.image, &recipe.options);
        }
        if enriched {
            stored.chip_model = recipe.chip_model;
        }
        return (name, changed);
    }
    let base = format!("{} · {}", recipe.model, recipe.medium);
    let name = available_name(&base, &config.recipes);
    recipe.name = name.clone();
    if let Some(template) = template {
        config.templates.insert(name.clone(), template);
    }
    config.recipes.insert(name.clone(), recipe);
    (name, true)
}

pub(super) fn name_base(base: &str) -> String {
    // Stay within both station name limits, including a possible numeric suffix.
    base.chars()
        .scan(0, |bytes, ch| {
            *bytes += ch.len_utf8();
            (*bytes <= 85).then_some(ch)
        })
        .collect()
}

fn available_name<T>(base: &str, entries: &BTreeMap<String, T>) -> String {
    let base = name_base(base);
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
pub(crate) fn restore_history(station: &Station, workbench: &WorkbenchState) -> Result<(), String> {
    let legacy = {
        let s = station.0.lock().map_err(err)?;
        if s.config.single_ports_migrated && s.config.usb_recipes_migrated {
            return Ok(());
        }
        !s.config.single_ports_migrated
    };
    let records = {
        let db = workbench.db.lock().map_err(err)?;
        let mut query = db.prepare(
            "SELECT t.task_id,d.id,t.details_json FROM task_history t JOIN devices d ON d.id=t.device_id
             WHERE t.status='success' AND t.kind='flash' AND t.finished_at IS NOT NULL
             AND d.board_uid GLOB 'imager-usb:*' AND (d.flasher_kind='openrockcli' OR (?1 AND d.flasher_kind='uuu'))
             AND t.details_json IS NOT NULL ORDER BY t.finished_at DESC, t.task_id DESC"
        ).map_err(err)?;
        let rows = query
            .query_map([legacy], |r| {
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
    let mut shared = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (task, device, detail) in records {
        if station
            .0
            .lock()
            .map_err(err)?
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
            if port.recipe.kind == "openrockcli" {
                shared.push(port);
            } else if legacy && seen.insert(device.usb_binding) {
                bindings.push(port);
            }
        }
    }
    let mut station = station.0.lock().map_err(err)?;
    // A settings cleanup may have retired the legacy records while we read them.
    if station.config.single_ports_migrated && station.config.usb_recipes_migrated {
        return Ok(());
    }
    let mut config = station.config.clone();
    let migrate_legacy_ports = !config.single_ports_migrated;
    if migrate_legacy_ports {
        for binding in bindings {
            binding.insert(&mut config, PortEvidence::LegacyFlash);
        }
        config.single_ports_migrated = true;
    }
    if !config.usb_recipes_migrated {
        for binding in shared {
            binding.insert(
                &mut config,
                if migrate_legacy_ports {
                    PortEvidence::LegacyFlash
                } else {
                    PortEvidence::SavedObservation
                },
            );
        }
        config.usb_recipes_migrated = true;
    }
    associate_pending(&mut config);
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
            if detail["rawArtifacts"].is_null() {
                let image = args.get(1)?.as_str()?;
                if !Path::new(image).is_absolute() {
                    return None;
                }
                // Accept only the exact command emitted by the vendor wizard.
                // RAW and customised jobs require their own typed options.
                let flags = if args.get(2) == Some(&json!("--output"))
                    && args.get(3) == Some(&json!("jsonl"))
                {
                    &args[4..]
                } else {
                    &args[2..]
                };
                if args[0] != "flash"
                    || flags
                        != [
                            "--verify",
                            "true",
                            "--mode",
                            "full_erase",
                            "--post-action",
                            "reboot",
                            "--bus",
                            bus,
                            "--port",
                            path,
                        ]
                {
                    return None;
                }
                let options: flasher::LocalFlashOptions = serde_json::from_value(
                    json!({"systemType":"vendor", "vendorSetup":{"route":"rk-update"}}),
                )
                .ok()?;
                return Some(SuccessfulBinding::board(
                    device,
                    binding.clone(),
                    physical,
                    device.name.clone(),
                    "eMMC".into(),
                    image,
                    json!(options),
                    None,
                ));
            }
            if arg("--storage") != Some("emmc") {
                return None;
            }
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

    fn sample(physical: &str, binding: &str, model: &str) -> SuccessfulBinding {
        SuccessfulBinding {
            binding: binding.into(),
            physical: physical.into(),
            template: None,
            recipe: Recipe {
                name: String::new(),
                model: model.into(),
                chip_model: None,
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
    fn successful_image_replaces_default_only_for_the_same_flash_settings() {
        let mut c = Config::default();
        let first = || sample("socket", "key", "RK3576");
        first().insert(&mut c, PortEvidence::LiveFlash);
        let mut next = first();
        next.recipe.image = "new.img".into();
        assert!(next.insert(&mut c, PortEvidence::LiveFlash));
        assert_eq!(c.recipes.len(), 1);
        let name = "RK3576 · eMMC";
        assert_eq!(c.recipes[name].image, "new.img");
        first().insert(&mut c, PortEvidence::LegacyFlash);
        assert_eq!(c.recipes[name].image, "new.img");
        for (key, value) in [("mode", "partition"), ("loaderPath", "other.bin")] {
            let mut distinct = first();
            distinct.recipe.options[key] = json!(value);
            distinct.insert(&mut c, PortEvidence::LiveFlash);
        }
        let mut sd = first();
        sd.recipe.medium = "SD".into();
        sd.insert(&mut c, PortEvidence::LiveFlash);
        assert_eq!(c.recipes.len(), 4);
        assert_eq!(c.recipes[name].image, "new.img");
    }

    #[test]
    fn legacy_image_variants_merge_using_success_history_and_keep_board_wiring() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.sqlite");
        let base = "RK3576 · eMMC";
        let alias = "RK3576 · eMMC (2)";
        {
            let station = Station::open(&path).unwrap();
            let mut s = station.0.lock().unwrap();
            let mut c = Config::default();
            sample("socket", "key", "RK3576").insert(&mut c, PortEvidence::LiveFlash);
            let mut second = c.recipes[base].clone();
            second.name = alias.into();
            second.image = "new.img".into();
            c.recipes.insert(alias.into(), second);
            c.wizard_usb_recipes.insert(alias.into());
            c.device_flash_grants.insert(alias.into());
            c.last_product = alias.into();
            let port = c.ports.values_mut().next().unwrap();
            port.selected = alias.into();
            port.routes.insert(alias.into(), "key".into());
            port.factory_routes.insert(alias.into(), "key".into());
            port.boards = serde_json::from_value(json!({
                (base): [{"id":"a","name":"板 1","serial":{"port":"COM2","vid":1,"pid":2,"serialNumber":"s"}}],
                (alias): [{"id":"b","name":"板 1","power":{"controllerId":"hub","gpio":7,"activeHigh":true,"agentControl":false}}]
            })).unwrap();
            s.save(c).unwrap();
            for (product, image, status, time) in [(alias, "new.img", "success", 20), (base, "system.img", "success", 30), (alias, "new.img", "failed", 40)] {
                s.db.execute("INSERT INTO jobs(id,port,product,actor,image,started,finished,status) VALUES(?1,'A',?2,'manual',?3,0,?1,?4)",
                    rusqlite::params![time, product, image, status]).unwrap();
            }
        }
        for _ in 0..2 {
            let station = Station::open(&path).unwrap();
            let s = station.0.lock().unwrap();
            let c = &s.config;
            assert_eq!(c.recipes.len(), 1);
            assert_eq!(c.recipes[base].image, "system.img");
            assert_eq!(c.last_product, base);
            assert!(c.device_flash_grants.contains(base) && !c.device_flash_grants.contains(alias));
            let p = c.ports.values().next().unwrap();
            assert_eq!(p.selected, base);
            assert_eq!(p.routes.len(), 1);
            assert_eq!(p.factory_routes[base], "key");
            assert!(!p.agent_flash);
            let boards = &p.boards[base];
            assert_eq!(boards.len(), 2);
            assert_eq!(boards[0].serial.as_ref().unwrap().port, "COM2");
            assert_eq!(boards[1].id, "b");
            assert_eq!(json!(boards[1].power)["agentControl"], false);
            assert_ne!(boards[0].name, boards[1].name);
        }
    }

    #[test]
    fn legacy_board_names_identify_only_unambiguous_catalog_platforms() {
        let profile = |model| sample("a", "a", model).recipe;
        assert!(profile("RK3588").same_usb_platform(&profile("RK3588-EVB1")));
        assert!(!profile("RK3588").same_usb_platform(&profile("RK3588S")));
        assert!(!profile("bench A").same_usb_platform(&profile("bench A")));
        let mut custom = profile("bench A");
        custom.chip_model = Some("RK3576".into());
        assert!(!custom.same_flash_settings(&profile("bench A")));
        assert!(custom.same_usb_platform(&profile("DshanPI-A1")));
        let mut unrelated = custom.clone();
        unrelated.kind = "card".into();
        assert!(!custom.same_usb_platform(&unrelated));
    }

    #[test]
    fn same_platform_on_one_socket_links_distinct_profiles_and_recovers_pending_ones() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("station.sqlite");
        let station = Station::open(&path).unwrap();
        let mut state = station.0.lock().unwrap();
        let mut config = state.config.clone();
        let socket = "physical-a";
        // The original wizard stored only the board alias.
        assert!(sample(socket, "key-a", "DshanPI-A1").insert(&mut config, PortEvidence::LiveFlash));
        let mut rescue = sample(socket, "loader-a", "Custom board");
        rescue.recipe.chip_model = Some("RK3576".into());
        rescue.recipe.image = "rescue.img".into();
        assert!(rescue.insert(&mut config, PortEvidence::LiveFlash));
        let name = "USB 端口 key-a";
        assert_eq!(config.ports[name].routes["Custom board · eMMC"], "loader-a");
        assert_eq!(config.ports[name].selected, "DshanPI-A1 · eMMC");
        assert!(sample(socket, "other-key", "RK3568").insert(&mut config, PortEvidence::LiveFlash));
        let mut other_image = sample("physical-b", "key-b", "RK3576");
        other_image.recipe.image = "other.img".into();
        assert!(other_image.insert(&mut config, PortEvidence::LiveFlash));
        let port = config.ports.get_mut(name).unwrap();
        assert!(!port.routes.contains_key("RK3576 · eMMC"));
        // Simulate a previous installation that left the matching recipe pending.
        port.observed_routes.insert(
            "Custom board · eMMC".into(),
            port.routes.remove("Custom board · eMMC").unwrap(),
        );
        port.enabled = false;
        state.save(config).unwrap();
        drop(state);
        drop(station);
        let station = Station::open(&path).unwrap();
        let state = station.0.lock().unwrap();
        let port = &state.config.ports[name];
        assert_eq!(port.routes.len(), 2);
        assert_eq!(port.routes["Custom board · eMMC"], "loader-a");
        assert_eq!(port.observed_routes.len(), 1);
        assert_eq!(port.observed_routes["RK3568 · eMMC"], "other-key");
        assert_eq!(port.selected, "DshanPI-A1 · eMMC");
        assert!(!port.enabled && !port.agent_flash && !port.agent_bind);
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
            let mut first = sample(physical, "0:first", "RK3576");
            first.recipe.device_id = Some(17);
            first.recipe.options["vendorSetup"] = json!({"targetKey":"0:first","route":"rk-emmc"});
            assert!(first.insert(&mut c, PortEvidence::SavedObservation));
            assert!(c.ports.is_empty());
            c.ports.insert(
                "USB 端口 9.2".into(),
                Port {
                    selected: "RK3576 · eMMC".into(),
                    physical: physical.into(),
                    routes: BTreeMap::from([("RK3576 · eMMC".into(), "0:first".into())]),
                    ..Default::default()
                },
            );
            assert!(sample(physical, "1:first", "RK3568").insert(&mut c, PortEvidence::LiveFlash));
            assert!(sample(physical, "1:first", "RK3568").insert(&mut c, PortEvidence::LiveFlash));
            assert!(!sample(physical, "1:first", "RK3568").insert(&mut c, PortEvidence::LiveFlash));
            let mut second = sample(other, "1:other", "RK3576");
            second.recipe.device_id = Some(28);
            second.recipe.options["vendorSetup"] = json!({"targetKey":"1:other","route":"rk-emmc"});
            assert!(second.insert(&mut c, PortEvidence::LiveFlash));
            assert!(
                !c.ports
                    .values()
                    .find(|p| p.physical == other)
                    .unwrap()
                    .agent_flash
            );
            s.save(c).unwrap();
        }
        drop(station);
        let station = Station::open(&path).unwrap();
        let s = station.0.lock().unwrap();
        assert_eq!(s.config.ports.len(), 2);
        assert_eq!(s.config.recipes.len(), 2);
        let p = &s.config.ports["USB 端口 9.2"];
        assert!(!p.enabled && !p.agent_flash);
        assert_eq!(p.routes.len(), 2);
        assert_eq!(p.selected, "RK3576 · eMMC");
        assert_eq!(p.routes["RK3568 · eMMC"], "1:first");
        assert_eq!(
            s.config.recipes[&p.selected].options["loaderPath"],
            "loader.bin"
        );
        assert!(s.config.device_flash_grants.is_empty());
    }

    #[test]
    fn rc16_vendor_flash_can_be_bound_offline_without_inheriting_agent_access() {
        use crate::station::{mcp::port_listing, save_port, select_grant, PortSetup};
        let dir = tempfile::tempdir().unwrap();
        let station_path = dir.path().join("station.sqlite");
        let station = Station::open(&station_path).unwrap();
        let wb = WorkbenchState::open(&dir.path().join("workbench.sqlite")).unwrap();
        let (bus, path, physical) = if cfg!(windows) {
            (
                "0",
                "PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(9)#USB(1)",
                "location:pciroot(0)#pci(1400)#usbroot(0)#usb(9)#usb(1)",
            )
        } else {
            ("1", "9.1", "1:9.1")
        };
        let key = format!("{bus}:{path}");
        let rk = "RK3576 · eMMC";
        let usb = "USB 端口 9.1";
        let image = dir.path().join("android14-update.img");
        {
            let db = wb.db.lock().unwrap();
            let dev =
                storage::basic_flash_target(&db, "RK3576", "rockchip", "openrockcli", "", &key)
                    .unwrap();
            let detail = json!({"arguments":["flash",image,"--output","jsonl","--verify","true","--mode","full_erase","--post-action","reboot","--bus",bus,"--port",path]});
            let mut wrong = detail.clone();
            wrong["arguments"][13] = json!("other-port");
            assert!(recover(&dev, &wrong).is_none());
            let mut raw = detail.clone();
            raw["arguments"]
                .as_array_mut()
                .unwrap()
                .push(json!("--raw"));
            assert!(recover(&dev, &raw).is_none());
            for (task, status) in [
                ("single", "success"),
                ("failed", "failed"),
                ("station", "success"),
            ] {
                let mut logged = detail.clone();
                if task != "single" {
                    logged["arguments"][1] = json!(dir.path().join(format!("{task}.img")));
                }
                db.execute("INSERT INTO task_history(task_id,kind,device_id,status,started_at,finished_at,details_json) VALUES(?1,'flash',?2,?3,1,?4,?5)",
                    rusqlite::params![task, dev.id, status, if task == "single" { 2 } else { 3 }, logged.to_string()]).unwrap();
            }
        }
        {
            let mut s = station.0.lock().unwrap();
            s.db.execute_batch(
                "INSERT INTO jobs(id,port,product,actor,image,started,finished,status,native)
                VALUES('job','usb','F101','agent','old.img',1,3,'success','station')",
            )
            .unwrap();
            let mut c = Config {
                single_ports_migrated: true,
                ..Config::default()
            };
            c.ports.insert(usb.into(), serde_json::from_value(json!({"physical":physical,
                "selected":"F101","routes":{"F101":"f101-selector"},"enabled":true,"agentFlash":true,"agentBind":true,
                "serial":{"port":"COM19","vid":1,"pid":2,"serialNumber":"debug"},
                "power":{"controllerId":"box","gpio":4,"activeHigh":true,"agentControl":false}})).unwrap());
            s.save(c).unwrap();
        }
        restore_history(&station, &wb).unwrap();
        drop(station);
        let reopened = Station::open(&station_path).unwrap();
        restore_history(&reopened, &wb).unwrap();
        let mut s = reopened.0.lock().unwrap();
        assert_eq!(s.config.ports.len(), 1);
        assert_eq!(s.config.recipes[rk].image, image.to_str().unwrap());
        let port = &port_listing(&s, None)["ports"][usb];
        assert_eq!(port["selected"], "F101");
        assert_eq!(port["serial"]["port"], "COM19");
        assert_eq!(port["power"]["gpio"], 4);
        assert_eq!(port["pendingProducts"], json!([rk]));
        assert!(select_grant(&mut s, usb, rk, true).is_err());
        assert_eq!(s.config.ports[usb].recorded_binding(rk), Some(&key));
        save_port(
            &mut s,
            PortSetup {
                name: usb.into(),
                recipe: rk.into(),
                binding: key,
                enabled: true,
                agent_flash: true,
                agent_bind: true,
                agent_serial: None,
                create_only: false,
                additional_recipes: Default::default(),
            },
            physical.into(),
        )
        .unwrap();
        select_grant(&mut s, usb, "F101", true).unwrap();
        select_grant(&mut s, usb, rk, true).unwrap();
        let port = &port_listing(&s, None)["ports"][usb];
        assert_eq!(port["model"], "RK3576");
        assert_eq!(port["pendingProducts"], json!([]));
        assert_eq!(port["routes"].as_object().unwrap().len(), 2);
    }
}
