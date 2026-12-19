pub(crate) mod batch;
pub(crate) mod debug_boards;
pub(crate) mod execute;
pub(crate) mod devices;
pub(crate) mod maintenance;
pub(crate) mod mcp;
pub(crate) mod online;
pub(crate) mod power;
mod recipe_profiles;
pub(crate) mod serial_binding;
mod serial_mcp;
pub(crate) mod single;
mod topology;
#[cfg(all(windows, feature = "a1-ui-test"))]
pub(crate) mod ui_test;

#[cfg(windows)]
pub(crate) fn rk3576_location(key: &str) -> Result<String, String> {
    topology::Resolver::new()?.resolve(key, 0x2207, 0x350e)
        .ok_or_else(|| format!("无法唯一匹配 RK3576 物理端口 USB {key}"))
}

use crate::workbench::{storage, types::DeviceConfig, WorkbenchState};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};
use tauri::{AppHandle, Emitter, Manager};

pub(super) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Recipe {
    pub name: String,
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chip_model: Option<String>,
    medium: String,
    kind: String,
    image: String,
    options: Value,
    device_id: Option<i64>,
    #[serde(default)]
    candidate_id: Option<String>,
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Port {
    #[serde(default)]
    boards: BTreeMap<String, Vec<debug_boards::DebugBoard>>,
    // Pre-multi-board data is consumed when the station opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    power: Option<power::PowerBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    serial: Option<crate::serial::commands::SerialIdentity>,
    #[serde(default)]
    physical: String,
    // For each admitted recipe store the native physical selector picked by the operator.
    routes: BTreeMap<String, String>,
    // Successful writes for a chip platform not yet bound to this port.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    observed_routes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    factory_routes: BTreeMap<String, String>,
    selected: String,
    enabled: bool,
    agent_flash: bool,
    agent_bind: bool,
    #[serde(default)]
    agent_serial: bool,
}
impl Port {
    fn recorded_binding(&self, recipe: &str) -> Option<&String> {
        self.routes.get(recipe).or_else(|| self.observed_routes.get(recipe))
    }

    fn factory_binding(&self, recipe: &str) -> Option<&String> {
        self.factory_routes
            .get(recipe)
            .or_else(|| self.routes.get(recipe))
    }

    fn matches_binding(&self, binding: &str) -> bool {
        self.routes
            .values()
            .chain(self.factory_routes.values())
            .chain(self.observed_routes.values())
            .any(|key| key == binding)
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Config {
    #[serde(default)]
    device_flash_grants: BTreeSet<String>,
    #[serde(default)]
    power_control_enabled: bool,
    #[serde(default)]
    single_ports_migrated: bool,
    #[serde(default)]
    usb_recipes_migrated: bool,
    #[serde(default)]
    wizard_usb_recipes: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    named_recipes: BTreeSet<String>,
    recipes: BTreeMap<String, Recipe>,
    ports: BTreeMap<String, Port>,
    #[serde(default)]
    templates: BTreeMap<String, SavedFlasher>,
    #[serde(default)]
    last_product: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    batch_capacity: Option<usize>,
    #[serde(default)]
    mcp_lan_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mcp_startup_port: Option<std::num::NonZeroU16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mcp_manual_port: Option<std::num::NonZeroU16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history_cleanup: Option<maintenance::HistoryCleanup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_history_cleanup_ms: Option<i64>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct SavedFlasher {
    path: String,
    args: String,
}
pub struct Station(Mutex<Inner>, tokio::sync::Mutex<()>, Mutex<()>);
struct Inner {
    db: Connection,
    config: Config,
    busy: BTreeSet<String>,
    // Live native selector -> physical socket while a shared recipe is executing.
    device_targets: BTreeMap<String, String>,
    batch: Option<batch::Batch>,
    server: Option<mcp::Server>,
    mcp_startup_error: Option<String>,
    last_client: Option<Value>,
    last_rejection: Option<Value>,
}
impl Station {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(err)?;
        }
        let db = Connection::open(path).map_err(err)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS settings(id INTEGER PRIMARY KEY, data TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS jobs(id TEXT PRIMARY KEY,batch TEXT,port TEXT NOT NULL,product TEXT NOT NULL,actor TEXT NOT NULL,
          image TEXT NOT NULL,sha TEXT NOT NULL DEFAULT '',started INTEGER NOT NULL,finished INTEGER,status TEXT NOT NULL,detail TEXT NOT NULL DEFAULT '',native TEXT);
          CREATE TABLE IF NOT EXISTS progress(job TEXT PRIMARY KEY,percent REAL,phase TEXT);
          CREATE INDEX IF NOT EXISTS jobs_by_actor_status ON jobs(actor,status);
          CREATE INDEX IF NOT EXISTS jobs_by_time ON jobs(started DESC);
          CREATE INDEX IF NOT EXISTS jobs_by_native ON jobs(native) WHERE native IS NOT NULL;
          UPDATE jobs SET status='interrupted', finished=unixepoch(), detail='软件已退出，请核对设备后重新提交' WHERE finished IS NULL;").map_err(err)?;
        let data: String = db
            .query_row(
                "SELECT COALESCE((SELECT data FROM settings WHERE id=1),'{}')",
                [],
                |r| r.get(0),
            )
            .map_err(err)?;
        let config = if data == "{}" {
            Config::default()
        } else {
            serde_json::from_str(&data).map_err(err)?
        };
        let mut inner = Inner {
            db,
            config,
            busy: Default::default(),
            device_targets: Default::default(),
            batch: None,
            server: None,
            mcp_startup_error: None,
            last_client: None,
            last_rejection: None,
        };
        let mut config = inner.config.clone();
        let merged = recipe_profiles::merge_duplicates(&mut config, &inner.db, path).unwrap_or_else(|e| {
            log::warn!("Could not consolidate flash profiles: {e}");
            config = inner.config.clone();
            false
        });
        let associated = single::associate_pending(&mut config);
        if debug_boards::initialize(&mut config) || associated || merged {
            inner.save(config)?;
        }
        Ok(Self(
            Mutex::new(inner),
            tokio::sync::Mutex::new(()),
            Mutex::new(()),
        ))
    }
}
fn state(app: &AppHandle) -> &Station {
    app.state::<Station>().inner()
}
fn lock(app: &AppHandle) -> Result<MutexGuard<'_, Inner>, String> {
    state(app).0.lock().map_err(err)
}
impl Inner {
    fn save(&mut self, mut c: Config) -> Result<(), String> {
        debug_boards::initialize(&mut c);
        self.db
            .execute(
                "INSERT OR REPLACE INTO settings VALUES(1,?)",
                [serde_json::to_string(&c).map_err(err)?],
            )
            .map_err(err)?;
        self.config = c;
        Ok(())
    }
    fn reserved(&self, port: &str) -> bool {
        self.config.ports.get(port).is_some_and(|p| {
            self.batch.as_ref().is_some_and(|b| b.reserves_port(p))
        })
    }
}
pub fn busy<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    app.try_state::<Station>().is_some_and(|s| {
        s.0.lock()
            .map_or(true, |v| v.batch.is_some() || !v.busy.is_empty())
    })
}

pub(crate) fn resource(app: &AppHandle, binding: &str) -> String {
    let physical = app.try_state::<Station>().and_then(|s| {
        s.0.lock().ok().and_then(|s| {
            s.batch
                .as_ref()
                .and_then(|b| b.physical_for(binding))
                .or_else(|| s.config
                .ports
                .values()
                .find(|p| p.matches_binding(binding))
                .map(|p| p.physical.clone()))
        })
    });
    usb_resource(physical.as_deref().unwrap_or(binding))
}
fn usb_resource(binding: &str) -> String {
    let key = binding.trim().to_ascii_lowercase();
    // RockUSB reports bus:Windows-location. Use the same hardware lock before
    // and after a new USB connection is registered as fixed wiring.
    if let Some((bus, path)) = key.split_once(':') {
        if bus.parse::<u16>().is_ok() && topology::usb_chain(path).is_some() {
            return format!("usb:location:{path}");
        }
    }
    format!("usb:{key}")
}
pub(crate) fn check_manual(app: &AppHandle, binding: &str) -> Result<(), String> {
    let Some(station) = app.try_state::<Station>() else {
        return Ok(());
    };
    let s = station.0.lock().map_err(err)?;
    if s.device_targets.contains_key(binding) {
        return Err("所选设备正在烧录".into());
    }
    if s.batch.as_ref().and_then(|b| b.physical_for(binding)).is_some() {
        return Err("当前 USB 口正在用于批量烧录".into());
    }
    for (name, p) in &s.config.ports {
        if p.matches_binding(binding) && (s.reserved(name) || s.busy.contains(name) || !p.enabled) {
            return Err(format!("端口 {name} 已停用或被占用"));
        }
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentSinglePort {
    name: String,
    binding: String,
    kind: String,
    finished_at: i64,
}

#[tauri::command]
pub fn station_recent_single_ports(app: AppHandle) -> Result<Vec<RecentSinglePort>, String> {
    let wb = app.state::<Arc<WorkbenchState>>();
    let candidates = {
        let db = wb.db.lock().map_err(err)?;
        let mut query = db
            .prepare(
                "SELECT t.task_id, d.name, d.usb_binding, d.flasher_kind, t.finished_at
             FROM task_history t JOIN devices d ON d.id=t.device_id
             WHERE t.kind='flash' AND t.status='success' AND t.finished_at IS NOT NULL
               AND d.board_uid GLOB 'imager-usb:*' AND trim(d.usb_binding)<>''
             ORDER BY t.finished_at DESC, t.task_id DESC LIMIT 500",
            )
            .map_err(err)?;
        let rows = query
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    RecentSinglePort {
                        name: row.get(1)?,
                        binding: row.get(2)?,
                        kind: row.get(3)?,
                        finished_at: row.get::<_, i64>(4)?.saturating_mul(1000),
                    },
                ))
            })
            .map_err(err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?
    };
    let station = lock(&app)?;
    let mut linked = station
        .db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM jobs WHERE native=?1)")
        .map_err(err)?;
    let mut seen = BTreeSet::new();
    let mut ports = Vec::new();
    for (task, port) in candidates {
        if linked
            .query_row([task], |row| row.get::<_, bool>(0))
            .map_err(err)?
        {
            continue;
        }
        if seen.insert((port.binding.clone(), port.kind.clone(), port.name.clone())) {
            ports.push(port);
        }
        if ports.len() == 50 {
            break;
        }
    }
    Ok(ports)
}

#[tauri::command]
pub fn station_state(app: AppHandle) -> Result<Value, String> {
    let s = lock(&app)?;
    let reserved_ports: Vec<_> = s.config.ports.keys().filter(|name| s.reserved(name)).collect();
    Ok(
        json!({"recipes":s.config.recipes,"ports":s.config.ports,"reservedPorts":reserved_ports,"lastProduct":s.config.last_product,"batchCapacity":batch::capacity(&s.config),"busy":s.busy,"batch":s.batch,
            "endpoint":s.server.as_ref().map(mcp::Server::endpoint),
            "token":s.server.as_ref().filter(|_| !cfg!(all(windows, feature = "a1-ui-test"))).map(|server| &server.token),
            "deviceFlashGrants":s.config.device_flash_grants,"powerControlEnabled":s.config.power_control_enabled,
            "mcpStartupPort":s.config.mcp_startup_port,
            "mcpManualPort":s.config.mcp_manual_port,
            "mcpStartupError":s.mcp_startup_error,
            "historyCleanupDays":s.config.history_cleanup.map(|schedule| schedule.days),
            "lanEnabled":s.config.mcp_lan_enabled,
            "lanEndpoint":s.server.as_ref().and_then(mcp::Server::lan_endpoint),
            "lanError":s.server.as_ref().and_then(|server| server.lan_error.as_deref())}),
    )
}

#[tauri::command]
pub fn station_recipe(
    app: AppHandle,
    recipe: Recipe,
    create_only: Option<bool>,
) -> Result<(), String> {
    if !Path::new(&recipe.image).is_absolute()
        || recipe.name.trim().is_empty()
        || recipe.name.len() > 180
        || recipe.model.trim().is_empty()
        || recipe.medium.trim().is_empty()
        || !Path::new(&recipe.image).is_file()
    {
        return Err("请选择产品名、目标介质及本机镜像文件".into());
    }
    let mut saved = None;
    if recipe.kind != "card" {
        vendor(&recipe.kind)?;
        if recipe.device_id.is_some() {
            let d = source_device(&app, &recipe)?;
            if d.flasher_kind != recipe.kind {
                return Err("设备与烧录后端不匹配".into());
            }
            saved = Some(SavedFlasher {
                path: d.flasher_path,
                args: d.flasher_args,
            });
        }
        serde_json::from_value::<crate::workbench::flasher::LocalFlashOptions>(
            recipe.options.clone(),
        )
        .map_err(err)?;
    }
    let mut s = lock(&app)?;
    if create_only == Some(true) && s.config.recipes.contains_key(&recipe.name) {
        return Err("已有同名产品配置，请使用其他名称".into());
    }
    let active_recipe: bool = s.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM jobs WHERE finished IS NULL AND product=?1)",
        [&recipe.name], |row| row.get(0)
    ).map_err(err)?;
    if active_recipe || s.busy.iter().any(|name| {
        s.config
            .ports
            .get(name)
            .is_some_and(|p| p.factory_binding(&recipe.name).is_some())
    }) {
        return Err("请等待使用该配置的端口结束".into());
    }
    if s.batch.as_ref().is_some_and(|b| b.recipe == recipe.name) {
        return Err("请先结束使用该产品的批次".into());
    }
    let mut c = s.config.clone();
    if serde_json::to_value(c.recipes.get(&recipe.name)).map_err(err)?
        == serde_json::to_value(&recipe).map_err(err)?
        && saved.as_ref() == c.templates.get(&recipe.name)
    {
        return Ok(());
    }
    if c.recipes.contains_key(&recipe.name) {
        c.wizard_usb_recipes.remove(&recipe.name);
        c.device_flash_grants.remove(&recipe.name);
        // Changed recipe content requires the operator to explicitly renew its port grants.
        for port in c.ports.values_mut() {
            port.routes.remove(&recipe.name);
            port.factory_routes.remove(&recipe.name);
            port.observed_routes.remove(&recipe.name);
            if port.selected == recipe.name {
                port.enabled = false;
            }
        }
    }
    c.templates.remove(&recipe.name);
    c.named_recipes.insert(recipe.name.clone());
    if let Some(t) = saved {
        c.templates.insert(recipe.name.clone(), t);
    }
    c.recipes.insert(recipe.name.clone(), recipe);
    s.save(c)
}
fn vendor(kind: &str) -> Result<&'static str, String> {
    match kind {
        "openixcli" => Ok("allwinner"),
        "openrockcli" => Ok("rockchip"),
        "uuu" => Ok("nxp"),
        "dfu-util" => Ok("st"),
        "k230" => Ok("kendryte"),
        _ => Err("未知烧录后端".into()),
    }
}
fn target_for(app: &AppHandle, r: &Recipe, binding: &str) -> Result<DeviceConfig, String> {
    let wb = app.state::<Arc<WorkbenchState>>();
    let db = wb.db.lock().map_err(err)?;
    storage::basic_flash_target(&db, &r.name, vendor(&r.kind)?, &r.kind, "", binding).map_err(err)
}
fn template(app: &AppHandle, r: &Recipe) -> Result<DeviceConfig, String> {
    let mut d = source_device(app, r)?;
    if let Some(t) = lock(app)?.config.templates.get(&r.name) {
        d.flasher_path = t.path.clone();
        d.flasher_args = t.args.clone();
    }
    Ok(d)
}
fn source_device(app: &AppHandle, r: &Recipe) -> Result<DeviceConfig, String> {
    let wb = app.state::<Arc<WorkbenchState>>();
    let db = wb.db.lock().map_err(err)?;
    storage::device_by_id(&db, r.device_id.ok_or("缺少单板配置")?).map_err(err)
}
#[derive(Clone, Serialize)]
pub struct Candidate {
    key: String,
    label: String,
    physical: String,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    identity: Option<devices::UsbIdentity>,
    #[serde(skip)]
    batch_eligible: bool,
    #[serde(skip)]
    card: Option<crate::imager_card::Card>,
}
fn discover(app: &AppHandle, r: &Recipe) -> Result<Vec<Candidate>, String> {
    if r.kind == "card" {
        return Ok(crate::imager_card::station_cards()?
            .into_iter()
            .filter(|c| !c.location.is_empty())
            .map(|c| Candidate {
                key: format!("location:{}", c.location),
                physical: format!("location:{}", c.location),
                label: c.name.clone(),
                identity: None,
                batch_eligible: true,
                card: Some(c),
            })
            .collect());
    }
    let path = if r.device_id.is_some() {
        let d = template(app, r)?;
        if d.flasher_kind != r.kind {
            return Err("设备配置已变化，请重新保存产品".into());
        }
        d.flasher_path
    } else {
        String::new()
    };
    let physical = topology::Resolver::new()?;
    Ok(
        crate::workbench::flasher::scan_flasher_devices(app, &r.kind, &path)?
            .into_iter()
            .filter_map(|u| {
                let physical = physical.for_flasher(&r.kind, &u.key, u.vid, u.pid)?;
                Some(Candidate {
                    identity: Some(devices::UsbIdentity::from_scan(&u)),
                    batch_eligible: batch::supports_target(r, &u),
                    key: u.key,
                    physical,
                    label: format!("{} · {}", u.chip, u.mode),
                    card: None,
                })
            })
            .collect(),
    )
}
#[tauri::command]
pub async fn station_scan(app: AppHandle, recipe: String) -> Result<Vec<Candidate>, String> {
    let r = lock(&app)?
        .config
        .recipes
        .get(&recipe)
        .cloned()
        .ok_or("请选择产品配置")?;
    tauri::async_runtime::spawn_blocking(move || discover(&app, &r))
        .await
        .map_err(err)?
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortSetup {
    name: String,
    recipe: String,
    binding: String,
    enabled: bool,
    agent_flash: bool,
    agent_bind: bool,
    #[serde(default)]
    agent_serial: Option<bool>,
    #[serde(default)]
    additional_recipes: BTreeSet<String>,
    #[serde(default)]
    create_only: bool,
}
#[tauri::command]
pub async fn station_port(app: AppHandle, setup: PortSetup) -> Result<(), String> {
    if setup.name.trim().is_empty() || setup.name.len() > 100 {
        return Err("请输入端口名称".into());
    }
    {
        let mut s = lock(&app)?;
        if let Some(port) = s.config.ports.get(&setup.name).filter(|p| {
            !p.physical.is_empty() && p.recorded_binding(&setup.recipe) == Some(&setup.binding)
        }) {
            let physical = port.physical.clone();
            return save_port(&mut s, setup, physical);
        }
    }
    let rows = station_scan(app.clone(), setup.recipe.clone()).await?;
    let mut matching = rows.into_iter().filter(|v| v.key == setup.binding);
    let first = matching.next().ok_or("请连接目标并选择唯一的物理端口")?;
    if matching.next().is_some() {
        return Err("USB 位置不唯一".into());
    }
    save_port(&mut *lock(&app)?, setup, first.physical)
}

fn save_port(s: &mut Inner, setup: PortSetup, physical: String) -> Result<(), String> {
    let PortSetup {
        name, recipe, binding, enabled, agent_flash, agent_bind, agent_serial, additional_recipes, create_only,
    } = setup;
    if s.device_targets.iter().any(|(key, path)| key == &binding || path == &physical) {
        return Err("请等待设备烧录结束".into());
    }
    if s.batch.as_ref().is_some_and(|b| b.reserves_location(&binding, &physical)) {
        return Err("当前烧录端口正在用于批量烧录".into());
    }
    if s.reserved(&name) || s.busy.contains(&name) {
        return Err("请等待端口任务结束".into());
    }
    let mut c = s.config.clone();
    if create_only && c.ports.contains_key(&name) {
        return Err("已存在同名烧录端口，请换一个名称".into());
    }
    let current = c.recipes.get(&recipe).ok_or("烧录配置已变化")?;
    if c.ports
        .iter()
        .any(|(n, p)| n != &name && (p.physical == physical || p.matches_binding(&binding)))
    {
        return Err("此物理端口已分配其他名称".into());
    }
    let mut additions = BTreeMap::new();
    for extra in additional_recipes {
        if extra == recipe {
            continue;
        }
        let profile = c.recipes.get(&extra).ok_or("待绑定的配置已移除，请重新选择")?;
        let recorded = c.ports.get(&name).and_then(|p| p.recorded_binding(&extra));
        let selector = match recorded {
            Some(key) => key,
            None if profile.kind == current.kind && profile.model == current.model => &binding,
            None => return Err(format!("请先用「{extra}」识别此烧录端口")),
        };
        additions.insert(extra, selector.clone());
    }
    let port = c.ports.entry(name).or_default();
    if !port.physical.is_empty() && port.physical != physical {
        return Err("这个名称已指向其他烧录端口，请选择原来的端口或使用新名称".into());
    }
    port.physical = physical;
    port.observed_routes.remove(&recipe);
    port.routes.insert(recipe.clone(), binding);
    for (extra, key) in additions {
        port.observed_routes.remove(&extra);
        port.routes.insert(extra, key);
    }
    port.selected = recipe;
    port.enabled = enabled;
    port.agent_flash = agent_flash;
    port.agent_bind = agent_bind;
    if let Some(granted) = agent_serial {
        port.agent_serial = granted;
    }
    single::associate_pending(&mut c);
    s.save(c)
}
#[tauri::command]
pub fn station_port_select(app: AppHandle, name: String, recipe: String) -> Result<(), String> {
    select_port_recipe(&mut *lock(&app)?, &name, &recipe)
}
fn select_port_recipe(s: &mut Inner, name: &str, recipe: &str) -> Result<(), String> {
    if s.reserved(name) || s.busy.contains(name) {
        return Err("请等待端口任务结束".into());
    }
    let mut c = s.config.clone();
    let port = c.ports.get_mut(name).ok_or("烧录端口已移除")?;
    if !port.routes.contains_key(recipe) || !c.recipes.contains_key(recipe) {
        return Err("此烧录端口尚未绑定该配置".into());
    }
    port.selected = recipe.to_owned();
    s.save(c)
}
#[tauri::command]
pub fn station_port_enabled(app: AppHandle, name: String, enabled: bool) -> Result<(), String> {
    set_port_enabled(&mut *lock(&app)?, &name, enabled)
}
fn set_port_enabled(s: &mut Inner, name: &str, enabled: bool) -> Result<(), String> {
    if s.reserved(name) || s.busy.contains(name) {
        return Err("请等待端口任务结束".into());
    }
    let mut c = s.config.clone();
    c.ports.get_mut(name).ok_or("未知端口")?.enabled = enabled;
    s.save(c)
}
#[tauri::command]
pub fn station_forget(app: AppHandle, name: String) -> Result<(), String> {
    let mut s = lock(&app)?;
    if s.reserved(&name) || s.busy.contains(&name) {
        return Err("请等待端口任务结束".into());
    }
    let mut c = s.config.clone();
    c.ports.remove(&name);
    s.save(c)
}
pub(super) fn rebind(
    app: &AppHandle,
    name: &str,
    recipe: &str,
    enabled: bool,
) -> Result<(), String> {
    select_grant(&mut *lock(app)?, name, recipe, enabled)
}
fn select_grant(s: &mut Inner, name: &str, recipe: &str, enabled: bool) -> Result<(), String> {
    if s.reserved(name) {
        return Err("端口属于工厂批次".into());
    }
    let mut c = s.config.clone();
    let p = c.ports.get_mut(name).ok_or("未知端口")?;
    if p.observed_routes.contains_key(recipe) {
        return Err("此配置只在单台烧录中使用过，请在端口管理中选中它，勾选「允许 Agent 更换配置」并保存。".into());
    }
    if !p.agent_bind {
        return Err("请先在端口管理中勾选「允许 Agent 更换配置」并保存。".into());
    }
    if !p.routes.contains_key(recipe) {
        return Err("该端口尚未绑定此配置，请先在端口管理中绑定。".into());
    }
    p.selected = recipe.into();
    p.enabled = enabled;
    s.save(c)
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Filter {
    pub port: Option<String>,
    pub product: Option<String>,
    pub batch: Option<String>,
    pub status: Option<String>,
    pub id: Option<String>,
    pub offset: Option<u32>,
    pub actor: Option<String>,
    pub query: Option<String>,
    pub limit: Option<u32>,
}
const JOB_COLUMNS: &str = "SELECT id,batch,port,product,actor,image,sha,started,finished,status,detail,native,percent,phase
    FROM jobs LEFT JOIN progress ON progress.job=jobs.id";

fn job_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"id":r.get::<_,String>(0)?,"batch":r.get::<_,Option<String>>(1)?,"port":r.get::<_,String>(2)?,"product":r.get::<_,String>(3)?,
        "actor":r.get::<_,String>(4)?,"image":r.get::<_,String>(5)?,"sha":r.get::<_,String>(6)?,"started":r.get::<_,i64>(7)?,"finished":r.get::<_,Option<i64>>(8)?,
        "status":r.get::<_,String>(9)?,"detail":r.get::<_,String>(10)?,"native":r.get::<_,Option<String>>(11)?,"progress":r.get::<_,Option<f64>>(12)?,"phase":r.get::<_,Option<String>>(13)?}),
    )
}

fn activity_changed(app: &AppHandle) {
    let _ = app.emit("station-activity-changed", ());
}

fn activity_snapshot(s: &Inner) -> Result<Value, String> {
    // Keep all active ports visible even after many short jobs have completed.
    let mut stmt = s.db.prepare_cached(&format!("{JOB_COLUMNS}
        WHERE actor='agent' AND (finished IS NULL OR jobs.rowid IN (
            SELECT rowid FROM jobs WHERE actor='agent' AND finished IS NOT NULL ORDER BY finished DESC, rowid DESC LIMIT 6))
        ORDER BY (finished IS NULL) DESC, COALESCE(finished, started) DESC, jobs.rowid DESC")).map_err(err)?;
    let jobs = stmt
        .query_map([], job_row)
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    let grants = s
        .config
        .ports
        .values()
        .filter(|p| p.enabled && p.agent_flash && p.routes.contains_key(&p.selected))
        .count();
    Ok(
        json!({"endpoint":s.server.as_ref().map(mcp::Server::endpoint), "authorizedPorts":grants,"authorizedProducts":s.config.device_flash_grants.len(),
        "lastClient":s.last_client, "lastRejection":s.last_rejection, "jobs":jobs}),
    )
}

#[tauri::command]
pub fn station_activity(app: AppHandle) -> Result<Value, String> {
    activity_snapshot(&*lock(&app)?)
}

#[tauri::command]
pub fn station_jobs(app: AppHandle, filter: Filter) -> Result<Vec<Value>, String> {
    let s = lock(&app)?;
    read_jobs(&s.db, filter).map_err(err)
}

fn read_jobs(db: &Connection, filter: Filter) -> rusqlite::Result<Vec<Value>> {
    let keyword = filter
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut q = db.prepare_cached(&format!(
        "{JOB_COLUMNS}
        WHERE (?1 IS NULL OR port=?1) AND (?2 IS NULL OR product=?2) AND (?3 IS NULL OR batch=?3)
        AND (?4 IS NULL OR status=?4) AND (?5 IS NULL OR id=?5) AND (?6 IS NULL OR actor=?6)
        AND (?7 IS NULL OR instr(lower(port),lower(?7))>0 OR instr(lower(product),lower(?7))>0
            OR instr(lower(batch),lower(?7))>0 OR instr(lower(id),lower(?7))>0
            OR instr(lower(image),lower(?7))>0)
        ORDER BY jobs.rowid DESC LIMIT ?8 OFFSET ?9"
    ))?;
    let rows = q.query_map(
        params![
            filter.port,
            filter.product,
            filter.batch,
            filter.status,
            filter.id,
            filter.actor,
            keyword,
            filter.limit.unwrap_or(100).clamp(1, 100),
            filter.offset.unwrap_or(0),
        ],
        job_row,
    )?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_launch_creates_the_station_database_in_a_new_profile() {
        let profile = tempfile::tempdir().unwrap();
        let database = profile.path().join("com.dshanpi.lynximager/imager-station.sqlite");
        assert!(!database.parent().unwrap().exists());
        Station::open(&database).unwrap();
        assert!(database.is_file());
    }

    #[test]
    fn history_search_combines_source_status_and_exact_filters_before_paging() {
        let directory = tempfile::tempdir().unwrap();
        let station = Station::open(&directory.path().join("station.sqlite")).unwrap();
        let state = station.0.lock().unwrap();
        for (id, batch, port, product, actor, image, status) in [
            (
                "a",
                Some("batch-T113"),
                "工位 01",
                "T113 原厂",
                "factory",
                "D:/images/test.img",
                "failed",
            ),
            (
                "b",
                Some("batch-T113"),
                "工位 01",
                "T113 主线",
                "factory",
                "D:/images/mainline.img",
                "success",
            ),
            (
                "c",
                Some("batch-T113"),
                "工位 01",
                "T113 主线",
                "factory",
                "D:/images/mainline.img",
                "failed",
            ),
            (
                "d",
                None,
                "USB-A",
                "T113 主线",
                "agent",
                "D:/images/mainline.img",
                "failed",
            ),
        ] {
            state.db.execute(
                "INSERT INTO jobs(id,batch,port,product,actor,image,started,status) VALUES(?,?,?,?,?,?,1,?)",
                params![id, batch, port, product, actor, image, status],
            ).unwrap();
        }
        let query = |offset| {
            read_jobs(
                &state.db,
                Filter {
                    actor: Some("factory".into()),
                    status: Some("failed".into()),
                    port: Some("工位 01".into()),
                    query: Some("  t113  ".into()),
                    offset: Some(offset),
                    limit: Some(1),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        assert_eq!(query(0)[0]["id"], "c");
        assert_eq!(query(1)[0]["id"], "a");
        assert!(query(2).is_empty());
        let file_matches = read_jobs(
            &state.db,
            Filter {
                query: Some("MAINLINE.IMG".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(file_matches.len(), 3);
        let literal = read_jobs(
            &state.db,
            Filter {
                query: Some("%".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(literal.is_empty());
    }

    #[test]
    fn a_factory_only_port_can_be_disabled_and_enabled_without_rebinding() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("station.sqlite");
        let station = Station::open(&database).unwrap();
        let mut state = station.0.lock().unwrap();
        state.config.ports.insert(
            "A".into(),
            Port {
                physical: "usb-a".into(),
                factory_routes: BTreeMap::from([("product".into(), "1:2.3".into())]),
                enabled: true,
                ..Port::default()
            },
        );

        state.busy.insert("A".into());
        assert!(set_port_enabled(&mut state, "A", false).is_err());
        assert!(state.config.ports["A"].enabled);
        state.busy.clear();
        set_port_enabled(&mut state, "A", false).unwrap();
        assert!(!state.config.ports["A"].enabled);
        set_port_enabled(&mut state, "A", true).unwrap();
        assert!(set_port_enabled(&mut state, "unknown", true).is_err());
        drop(state);
        drop(station);

        let reopened = Station::open(&database).unwrap();
        let saved = reopened.0.lock().unwrap();
        let port = &saved.config.ports["A"];
        assert!(port.enabled && port.selected.is_empty() && port.routes.is_empty());
        assert_eq!(port.factory_routes["product"], "1:2.3");
        assert_eq!(port.physical, "usb-a");
    }
}
