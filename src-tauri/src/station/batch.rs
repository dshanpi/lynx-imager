use super::*;
use crate::{
    hardware_safety::HardwareSafetyState,
    imager_card,
    workbench::{flasher, types::FlasherDeviceCandidate},
};
use std::time::{Duration, Instant};

pub(super) const DEFAULT_CAPACITY: usize = 50;
const MIN_CAPACITY: usize = 1;
const MAX_CAPACITY: usize = 999;
const REMOVAL_DELAY: Duration = Duration::from_secs(2);

pub(super) fn capacity(config: &Config) -> usize {
    config
        .batch_capacity
        .unwrap_or(DEFAULT_CAPACITY)
        .clamp(MIN_CAPACITY, MAX_CAPACITY)
}

fn slot_number(name: &str) -> usize {
    name.strip_prefix("工位 ")
        .and_then(|number| number.parse().ok())
        .unwrap_or(usize::MAX)
}

#[derive(Serialize)]
pub(super) struct Slot {
    pub binding: String,
    pub physical: String,
    pub status: String,
    pub detail: String,
    pub progress: Option<f64>,
    #[serde(skip)]
    pub absent_since: Option<Instant>,
    #[serde(skip)]
    pub card: Option<imager_card::Card>,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            binding: String::new(),
            physical: String::new(),
            status: "waiting".into(),
            detail: String::new(),
            progress: None,
            absent_since: None,
            card: None,
        }
    }
}

impl Slot {
    fn reserved(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "running")
    }

    fn wait_for_removal(&mut self, present: bool, now: Instant) {
        if self.reserved() || self.status == "waiting" {
            return;
        }
        if present {
            self.absent_since = None;
        } else if now.duration_since(*self.absent_since.get_or_insert(now)) >= REMOVAL_DELAY {
            self.status = "waiting".into();
            self.detail.clear();
            self.progress = None;
            self.card = None;
        }
    }
}

#[derive(Serialize)]
pub(super) struct Batch {
    pub id: String,
    pub recipe: String,
    pub accepting: bool,
    pub slots: BTreeMap<String, Slot>,
    pub ready: bool,
    message: String,
    #[serde(skip)]
    held_locations: BTreeMap<String, Option<Instant>>,
    #[serde(skip)]
    excess: BTreeSet<String>,
    #[serde(skip)]
    pub image_sha: Option<String>,
    #[serde(skip)]
    pub card_image: Option<imager_card::Image>,
}

impl Batch {
    pub fn new(id: String, recipe: String, capacity: usize) -> Self {
        let mut batch = Self {
            id,
            recipe,
            accepting: true,
            slots: BTreeMap::new(),
            ready: false,
            message: String::new(),
            held_locations: BTreeMap::new(),
            excess: BTreeSet::new(),
            image_sha: None,
            card_image: None,
        };
        batch.extend_slots(capacity);
        batch
    }

    fn extend_slots(&mut self, capacity: usize) {
        self.slots.extend(
            (self.slots.len() + 1..=capacity)
                .map(|number| (format!("工位 {number:02}"), Slot::default())),
        );
    }

    pub fn reserves_port(&self, port: &Port) -> bool {
        self.slots.values().any(|slot| {
            slot.reserved()
                && (slot.physical == port.physical || port.matches_binding(&slot.binding))
        })
    }

    pub fn reserves_location(&self, binding: &str, physical: &str) -> bool {
        self.slots
            .values()
            .any(|slot| slot.reserved() && (slot.binding == binding || slot.physical == physical))
    }

    pub fn physical_for(&self, binding: &str) -> Option<String> {
        self.slots
            .values()
            .find(|slot| slot.reserved() && (slot.binding == binding || slot.physical == binding))
            .map(|slot| slot.physical.clone())
    }

    fn scan_failed(&mut self, error: String) {
        self.message = error;
        for absence in self.held_locations.values_mut() {
            *absence = None;
        }
        for slot in self.slots.values_mut() {
            slot.absent_since = None;
        }
    }

    fn scan(
        &mut self,
        mut presence: BTreeSet<String>,
        mut found: Vec<Candidate>,
        now: Instant,
        blocked: impl Fn(&Candidate) -> bool,
    ) -> Vec<String> {
        self.message.clear();
        for target in &found {
            presence.insert(target.physical.clone());
        }
        let initial = !self.ready;
        if initial {
            self.held_locations = presence.iter().map(|key| (key.clone(), None)).collect();
            self.ready = true;
        } else {
            self.held_locations.retain(|key, absence| {
                if presence.contains(key) {
                    *absence = None;
                    true
                } else {
                    now.duration_since(*absence.get_or_insert(now)) < REMOVAL_DELAY
                }
            });
            self.excess
                .retain(|key| self.held_locations.contains_key(key));
        }
        for slot in self.slots.values_mut() {
            slot.wait_for_removal(presence.contains(&slot.physical), now);
        }

        let mut physical_counts = BTreeMap::new();
        let mut binding_counts = BTreeMap::new();
        for target in &found {
            *physical_counts.entry(target.physical.clone()).or_insert(0) += 1;
            *binding_counts.entry(target.key.clone()).or_insert(0) += 1;
        }
        found.sort_by(|a, b| a.physical.cmp(&b.physical));
        let mut starts = Vec::new();
        let mut ambiguous = 0;
        let mut unavailable = 0;
        for target in found.into_iter().filter(|target| target.batch_eligible) {
            if physical_counts[&target.physical] != 1 || binding_counts[&target.key] != 1 {
                ambiguous += 1;
                continue;
            }
            let existing = self
                .slots
                .iter()
                .find(|(_, slot)| slot.physical == target.physical);
            let held = self.held_locations.contains_key(&target.physical);
            if existing.is_some_and(|(_, slot)| slot.status != "waiting") {
                continue;
            }
            if blocked(&target) {
                unavailable += 1;
                self.held_locations.insert(target.physical, None);
                continue;
            }
            let name = match existing {
                Some((name, _)) if !held => Some(name.clone()),
                Some(_) => continue,
                None if held && !initial => continue,
                None => self
                    .slots
                    .iter()
                    .filter(|(_, slot)| slot.physical.is_empty())
                    .min_by_key(|(name, _)| slot_number(name))
                    .or_else(|| {
                        self.slots
                            .iter()
                            .filter(|(_, slot)| {
                                slot.status == "waiting" && !presence.contains(&slot.physical)
                            })
                            .min_by_key(|(name, _)| slot_number(name))
                    })
                    .map(|(name, _)| name.clone()),
            };
            let Some(name) = name else {
                self.excess.insert(target.physical.clone());
                self.held_locations.insert(target.physical, None);
                continue;
            };
            let slot = self
                .slots
                .get_mut(&name)
                .expect("selected batch slot exists");
            *slot = Slot {
                binding: target.key,
                physical: target.physical,
                status: if initial { "remove" } else { "queued" }.into(),
                card: target.card,
                ..Slot::default()
            };
            if !initial {
                starts.push(name);
            }
        }
        self.message = if !self.excess.is_empty() {
            if self.slots.values().any(|slot| slot.status == "waiting") {
                "此前超出烧录位数量的设备，请拔出后重新插入。".into()
            } else {
                format!(
                    "{} 个烧录位已满。多出的设备请在有空位后重新插入。",
                    self.slots.len()
                )
            }
        } else if ambiguous > 0 {
            "有设备无法唯一定位，请检查 USB 集线器或读卡器。".into()
        } else if unavailable > 0 {
            "有端口已停用或被其他任务占用。".into()
        } else {
            String::new()
        };
        starts
    }
}

pub(super) fn supports_target(recipe: &Recipe, device: &FlasherDeviceCandidate) -> bool {
    match recipe.kind.as_str() {
        "openixcli" => flasher::ensure_stable_allwinner_binding(&recipe.kind, &device.key).is_ok(),
        "openrockcli" => {
            if !matches!(
                device.mode.to_ascii_lowercase().as_str(),
                "maskrom" | "loader"
            ) {
                return false;
            }
            let expected = recipe.model.to_ascii_lowercase();
            let mut reported = device
                .chip
                .split(|c: char| !c.is_ascii_alphanumeric())
                .map(str::to_ascii_lowercase)
                .filter(|part| {
                    (part.starts_with("rk") || part.starts_with("rv"))
                        && part.as_bytes().get(2).is_some_and(u8::is_ascii_digit)
                })
                .peekable();
            if reported.peek().is_none() {
                return true;
            }
            reported.any(|name| {
                name == expected
                    || (matches!(name.as_str(), "rk3588" | "rk3588s")
                        && matches!(expected.as_str(), "rk3588" | "rk3588s"))
            })
        }
        "uuu" => {
            let report = device.chip.to_ascii_lowercase();
            let expected = recipe.model.to_ascii_lowercase().replace('.', "");
            !report.starts_with("mx")
                || expected
                    .strip_prefix('i')
                    .is_some_and(|soc| report.starts_with(soc))
        }
        _ => true,
    }
}

#[tauri::command]
pub async fn station_batch_start(app: AppHandle, recipe: String) -> Result<String, String> {
    let (r, template) = {
        let s = lock(&app)?;
        if s.batch.is_some() {
            return Err("请先结束当前批次".into());
        }
        let r = s.config.recipes.get(&recipe).cloned().ok_or("请选择产品")?;
        (r, s.config.templates.get(&recipe).cloned())
    };
    let product = r.clone();
    let (pins, image_sha) = tauri::async_runtime::spawn_blocking(move || {
        let mut pins = execute::inputs(&product, &product.image)?;
        let sha = if cfg!(windows) {
            Some(crate::file::hash_reader(&mut pins[0]).map_err(err)?.sha256)
        } else {
            None
        };
        Ok::<_, String>((pins, sha))
    })
    .await
    .map_err(err)??;
    let card_image = if cfg!(windows) && r.kind == "card" {
        Some(imager_card::imager_card_image(r.image.clone()).await?)
    } else {
        None
    };

    let mut s = lock(&app)?;
    if s.batch.is_some() {
        return Err("请先结束当前批次".into());
    }
    if s.config.recipes.get(&recipe) != Some(&r)
        || s.config.templates.get(&recipe) != template.as_ref()
    {
        return Err("产品已修改，请重新开始".into());
    }
    let mut saved = s.config.clone();
    saved.last_product = recipe.clone();
    s.save(saved)?;
    let id = format!("batch-{:x}", rand::random::<u64>());
    let mut batch = Batch::new(id.clone(), recipe, capacity(&s.config));
    batch.image_sha = image_sha;
    batch.card_image = card_image;
    s.batch = Some(batch);
    drop(s);

    let run_id = id.clone();
    tauri::async_runtime::spawn(async move {
        let _inputs = pins;
        watch(app, run_id, r).await;
    });
    Ok(id)
}

#[tauri::command]
pub fn station_batch_expand(app: AppHandle, slots: usize) -> Result<(), String> {
    expand(&mut *lock(&app)?, slots)
}

fn expand(s: &mut Inner, slots: usize) -> Result<(), String> {
    validate_capacity(slots)?;
    if slots > capacity(&s.config) {
        save_capacity(s, slots)?;
    }
    Ok(())
}

#[tauri::command]
pub fn station_batch_reduce(
    app: AppHandle,
    slots: usize,
    expected_slots: usize,
) -> Result<(), String> {
    reduce(&mut *lock(&app)?, slots, expected_slots)
}

fn reduce(s: &mut Inner, slots: usize, expected_slots: usize) -> Result<(), String> {
    validate_capacity(slots)?;
    if slots >= expected_slots {
        return Err("请输入要减少的烧录位数量".into());
    }
    let current = capacity(&s.config);
    if slots == current {
        return Ok(());
    }
    if current != expected_slots {
        return Err("烧录位总数已变化，请重新确认数量".into());
    }
    if let Some((name, _)) = s.batch.as_ref().and_then(|batch| {
        batch
            .slots
            .iter()
            .filter(|(name, slot)| slot.status != "waiting" && slot_number(name) > slots)
            .max_by_key(|(name, _)| slot_number(name))
    }) {
        return Err(format!(
            "烧录位 {:02} 尚未空闲，请等待任务结束并拔出设备",
            slot_number(name)
        ));
    }
    save_capacity(s, slots)
}

fn validate_capacity(slots: usize) -> Result<(), String> {
    if !(MIN_CAPACITY..=MAX_CAPACITY).contains(&slots) {
        return Err(format!("烧录位总数须在 {MIN_CAPACITY}–{MAX_CAPACITY} 之间"));
    }
    Ok(())
}

fn save_capacity(s: &mut Inner, slots: usize) -> Result<(), String> {
    let mut config = s.config.clone();
    config.batch_capacity = Some(slots);
    s.save(config)?;
    if let Some(batch) = &mut s.batch {
        if slots < batch.slots.len() {
            batch.slots.retain(|name, _| slot_number(name) <= slots);
        } else {
            batch.extend_slots(slots);
        }
    }
    Ok(())
}

#[tauri::command]
pub fn station_batch_stop(app: AppHandle) -> Result<(), String> {
    if let Some(batch) = &mut lock(&app)?.batch {
        batch.accepting = false;
        for slot in batch
            .slots
            .values_mut()
            .filter(|slot| slot.status == "queued")
        {
            slot.status = "waiting".into();
        }
    }
    Ok(())
}

async fn watch(app: AppHandle, id: String, recipe: Recipe) {
    loop {
        let draining = {
            let Ok(mut s) = lock(&app) else { return };
            let Some(b) = s.batch.as_ref().filter(|b| b.id == id) else {
                return;
            };
            if !b.accepting && !b.slots.values().any(|slot| slot.status == "running") {
                s.batch = None;
                return;
            }
            !b.accepting
        };
        if draining {
            tokio::time::sleep(Duration::from_millis(250)).await;
            continue;
        }
        let ctx = app.clone();
        let product = recipe.clone();
        let scan = tauri::async_runtime::spawn_blocking(move || {
            Ok::<_, String>((topology::present()?, discover(&ctx, &product)?))
        })
        .await
        .map_err(err)
        .and_then(|v| v);
        let starts = {
            let Ok(mut s) = lock(&app) else { return };
            let Inner {
                config,
                busy,
                device_targets,
                batch,
                ..
            } = &mut *s;
            let Some(b) = batch.as_mut().filter(|b| b.id == id) else {
                return;
            };
            if !b.accepting {
                continue;
            }
            match scan {
                Err(e) => {
                    log::warn!("Batch USB scan: {e}");
                    b.scan_failed("暂时无法检测 USB 设备，请检查连接或烧录驱动。".into());
                    Vec::new()
                }
                Ok((presence, found)) => {
                    let safety = app.state::<HardwareSafetyState>();
                    b.scan(presence, found, Instant::now(), |target| {
                        config.ports.iter().any(|(name, port)| {
                            (!port.enabled || busy.contains(name))
                                && (port.physical == target.physical
                                    || port.matches_binding(&target.key))
                        }) || device_targets.iter().any(|(key, path)| key == &target.key || path == &target.physical)
                            || safety.conflicts(&usb_resource(&target.physical))
                            || safety.conflicts(&usb_resource(&target.key))
                    })
                }
            }
        };
        for name in starts {
            if let Err(error) = execute::submit(&app, &name, None, "factory", Some((&id, &recipe))) {
                if let Ok(mut s) = lock(&app) {
                    if let Some(slot) = s
                        .batch
                        .as_mut()
                        .filter(|b| b.id == id && b.accepting)
                        .and_then(|b| b.slots.get_mut(&name))
                    {
                        slot.status = "failed".into();
                        slot.detail = error;
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(750)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(number: usize) -> Candidate {
        Candidate {
            key: format!("1:{number:02}"),
            physical: format!("usb-{number:02}"),
            label: String::new(),
            identity: None,
            batch_eligible: true,
            card: None,
        }
    }

    fn scan(batch: &mut Batch, numbers: &[usize], now: Instant) -> Vec<String> {
        batch.scan(
            BTreeSet::new(),
            numbers.iter().copied().map(target).collect(),
            now,
            |_| false,
        )
    }

    #[test]
    fn fifty_connected_devices_get_unique_slots_and_excess_requires_reinsertion() {
        let mut batch = Batch::new("test".into(), "product".into(), DEFAULT_CAPACITY);
        let now = Instant::now();
        assert!(scan(&mut batch, &[], now).is_empty());
        let mut connected: Vec<_> = (1..=51).collect();
        let starts = scan(&mut batch, &connected, now);
        assert_eq!(starts.len(), DEFAULT_CAPACITY);
        assert_eq!(starts[0], "工位 01");
        assert_eq!(starts[DEFAULT_CAPACITY - 1], "工位 50");
        assert_eq!(batch.slots["工位 50"].physical, "usb-50");
        assert!(batch.message.contains("烧录位已满"));
        assert!(scan(&mut batch, &connected, now).is_empty());
        batch.slots.get_mut("工位 01").unwrap().status = "success".into();
        connected.remove(0);
        let unplugged = now + Duration::from_secs(1);
        assert!(scan(&mut batch, &connected, unplugged).is_empty());
        assert!(scan(&mut batch, &connected, unplugged + REMOVAL_DELAY).is_empty());
        assert_eq!(batch.slots["工位 01"].status, "waiting");
        connected.pop();
        let excess_removed = now + Duration::from_secs(4);
        scan(&mut batch, &connected, excess_removed);
        scan(&mut batch, &connected, excess_removed + REMOVAL_DELAY);
        connected.push(51);
        assert_eq!(
            scan(&mut batch, &connected, excess_removed + REMOVAL_DELAY),
            ["工位 01"]
        );
        assert_eq!(batch.slots["工位 01"].physical, "usb-51");
    }

    #[test]
    fn existing_devices_and_non_flashing_usb_presence_require_reinsertion() {
        let mut batch = Batch::new("test".into(), "product".into(), DEFAULT_CAPACITY);
        let now = Instant::now();
        let presence = BTreeSet::from([target(2).physical]);
        assert!(batch
            .scan(presence, vec![target(1)], now, |_| false)
            .is_empty());
        assert_eq!(batch.slots["工位 01"].status, "remove");
        assert_eq!(scan(&mut batch, &[1, 2, 3], now), ["工位 02"]);
        let fast_reconnect = now + Duration::from_millis(100);
        scan(&mut batch, &[3], fast_reconnect);
        assert!(scan(&mut batch, &[1, 2, 3], fast_reconnect).is_empty());
        let disconnected = now + Duration::from_secs(1);
        scan(&mut batch, &[3], disconnected);
        scan(&mut batch, &[3], disconnected + REMOVAL_DELAY);
        assert_eq!(
            scan(&mut batch, &[1, 2, 3], disconnected + REMOVAL_DELAY),
            ["工位 01", "工位 03"]
        );
    }

    #[test]
    fn ambiguous_bindings_and_disabled_ports_do_not_enter_the_batch() {
        let mut batch = Batch::new("test".into(), "product".into(), DEFAULT_CAPACITY);
        let now = Instant::now();
        scan(&mut batch, &[], now);
        let mut duplicate = target(2);
        duplicate.key = target(1).key;
        let devices = vec![target(1), duplicate, target(3), target(4)];
        assert_eq!(
            batch.scan(BTreeSet::new(), devices, now, |candidate| candidate.key
                == "1:03"),
            ["工位 01"]
        );
        assert_eq!(batch.slots["工位 01"].binding, "1:04");
        assert!(scan(&mut batch, &[3, 4], now).is_empty());
    }

    #[test]
    fn expanding_a_live_batch_keeps_running_slots_and_persists_capacity() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("station.sqlite");
        let station = Station::open(&db).unwrap();
        let mut state = station.0.lock().unwrap();
        assert_eq!(capacity(&state.config), DEFAULT_CAPACITY);
        let mut batch = Batch::new("test".into(), "product".into(), DEFAULT_CAPACITY);
        let now = Instant::now();
        scan(&mut batch, &[], now);
        assert_eq!(scan(&mut batch, &[1], now), ["工位 01"]);
        batch.slots.get_mut("工位 01").unwrap().status = "running".into();
        state.batch = Some(batch);

        assert!(expand(&mut state, MAX_CAPACITY + 1).is_err());
        expand(&mut state, 101).unwrap();
        expand(&mut state, 100).unwrap();
        let batch = state.batch.as_mut().unwrap();
        assert_eq!(batch.slots.len(), 101);
        assert_eq!(batch.slots["工位 01"].status, "running");
        assert_eq!(batch.slots["工位 101"].status, "waiting");
        let starts = scan(batch, &(1..=101).collect::<Vec<_>>(), now);
        assert_eq!(starts.len(), 100);
        assert_eq!(starts[0], "工位 02");
        assert_eq!(&starts[97..], ["工位 99", "工位 100", "工位 101"]);
        drop(state);
        drop(station);

        let reopened = Station::open(&db).unwrap();
        let state = reopened.0.lock().unwrap();
        assert_eq!(capacity(&state.config), 101);
    }

    #[test]
    fn reducing_requires_empty_trailing_slots_and_can_persist_below_fifty() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("station.sqlite");
        let station = Station::open(&db).unwrap();
        let mut state = station.0.lock().unwrap();
        let mut batch = Batch::new("test".into(), "product".into(), DEFAULT_CAPACITY);
        batch.slots.get_mut("工位 04").unwrap().status = "running".into();
        batch.slots.get_mut("工位 49").unwrap().status = "success".into();
        state.batch = Some(batch);

        assert!(reduce(&mut state, 49, 51).is_err());
        assert!(reduce(&mut state, 48, 50).is_err());
        assert_eq!(capacity(&state.config), 50);
        reduce(&mut state, 49, 50).unwrap();
        assert!(!state.batch.as_ref().unwrap().slots.contains_key("工位 50"));
        state
            .batch
            .as_mut()
            .unwrap()
            .slots
            .get_mut("工位 49")
            .unwrap()
            .status = "waiting".into();
        assert!(reduce(&mut state, 3, 49).is_err());
        reduce(&mut state, 4, 49).unwrap();
        let batch = state.batch.as_ref().unwrap();
        assert_eq!(batch.slots.len(), 4);
        assert_eq!(batch.slots["工位 04"].status, "running");
        assert!(reduce(&mut state, 0, 4).is_err());
        drop(state);
        drop(station);

        let reopened = Station::open(&db).unwrap();
        let state = reopened.0.lock().unwrap();
        assert_eq!(capacity(&state.config), 4);
    }
}
