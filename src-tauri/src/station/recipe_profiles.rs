use super::{debug_boards::DebugBoard, err, single::name_base, Config, Port, Recipe};
use rusqlite::{params, Connection, OpenFlags};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

impl Recipe {
    fn automatic_number(&self) -> Option<u32> {
        let base = name_base(&format!("{} · {}", self.model, self.medium));
        if self.name == base {
            return Some(1);
        }
        self.name
            .strip_prefix(&base)?
            .strip_prefix(" (")?
            .strip_suffix(')')?
            .parse()
            .ok()
            .filter(|n| *n >= 2)
    }

    pub(super) fn same_flash_settings(&self, other: &Recipe) -> bool {
        let same_chip = match (self.platform_model(), other.platform_model()) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            (None, None) => true,
            _ => false,
        };
        if self.model != other.model
            || self.kind != other.kind
            || self.medium != other.medium
            || self.candidate_id != other.candidate_id
            || !same_chip
        {
            return false;
        }
        if self.candidate_id.is_some() {
            return self.device_id == other.device_id
                && self.image == other.image
                && self.options == other.options;
        }
        fn settings(options: &Value) -> Value {
            let mut options = options.clone();
            if let Some(map) = options.as_object_mut() {
                map.retain(|_, v| !v.is_null());
            }
            if let Some(setup) = options
                .get_mut("vendorSetup")
                .and_then(Value::as_object_mut)
            {
                setup.retain(|_, v| !v.is_null());
                setup.remove("targetKey"); // USB enumeration, not a write destination within the device.
                if setup.get("route").and_then(Value::as_str) == Some("nxp-uuu") {
                    setup.remove("dependencies"); // Reviewed files belonging to the selected UUU script.
                }
            }
            options
        }
        settings(&self.options) == settings(&other.options)
    }

    pub(super) fn use_successful_image(&mut self, image: &str, options: &Value) -> bool {
        let changed = self.image != image;
        if changed {
            self.image = image.to_owned();
        }
        if options
            .pointer("/vendorSetup/route")
            .and_then(Value::as_str)
            == Some("nxp-uuu")
        {
            let deps = options.pointer("/vendorSetup/dependencies");
            if let Some(setup) = self
                .options
                .get_mut("vendorSetup")
                .and_then(Value::as_object_mut)
            {
                if setup.get("dependencies") != deps {
                    if let Some(deps) = deps {
                        setup.insert("dependencies".into(), deps.clone());
                    } else {
                        setup.remove("dependencies");
                    }
                    return true;
                }
            }
        }
        changed
    }
}

impl Config {
    pub(super) fn automatic_recipe(&self, recipe: &Recipe) -> bool {
        !self.named_recipes.contains(&recipe.name)
            && recipe.automatic_number().is_some()
            && (recipe.kind == "card"
                || self.wizard_usb_recipes.contains(&recipe.name)
                || self
                    .ports
                    .values()
                    .any(|p| p.recorded_binding(&recipe.name).is_some()))
    }
}

fn empty_default(boards: &[DebugBoard]) -> bool {
    matches!(boards, [b] if b.name == "板 1" && b.power.is_none() && b.serial.is_none())
}

fn merge_port(port: &mut Port, keep: &str, old: &str) {
    let selected = port.selected == old;
    for routes in [
        &mut port.routes,
        &mut port.observed_routes,
        &mut port.factory_routes,
    ] {
        if let Some(key) = routes.remove(old) {
            if selected || !routes.contains_key(keep) {
                routes.insert(keep.to_owned(), key);
            }
        }
    }
    if port.routes.contains_key(keep) {
        port.observed_routes.remove(keep);
    }
    if selected {
        port.selected = keep.to_owned();
    }
    if let Some(old_boards) = port.boards.remove(old) {
        let boards = port.boards.entry(keep.to_owned()).or_default();
        if boards.is_empty() || empty_default(boards) {
            if !empty_default(&old_boards) || selected || boards.is_empty() {
                *boards = old_boards;
            }
        } else if !empty_default(&old_boards) {
            for mut board in old_boards {
                if boards.iter().any(|b| b.name == board.name) {
                    let base = if board.name == "板 1" {
                        "默认"
                    } else {
                        &board.name
                    };
                    board.name = (2..)
                        .map(|i| format!("{base} ({i})"))
                        .find(|name| !boards.iter().any(|b| &b.name == name))
                        .unwrap();
                }
                boards.push(board);
            }
        }
    }
}

fn last_success(
    recipe: &Recipe,
    db: &Connection,
    workbench: Option<&Connection>,
) -> Result<Option<i64>, String> {
    let station: Option<i64> = db
        .query_row(
            "SELECT MAX(finished) FROM jobs WHERE product=?1 AND image=?2 AND status='success'",
            params![recipe.name, recipe.image],
            |r| r.get(0),
        )
        .map_err(err)?;
    let native: Option<i64> = if let Some(wb) = workbench {
        wb.query_row(
            "SELECT MAX(t.finished_at) FROM task_history t JOIN devices d ON d.id=t.device_id
             WHERE t.kind='flash' AND t.status='success' AND d.flasher_kind=?1
             AND (t.device_id=?2 OR d.name=?3) AND json_valid(t.details_json)
             AND (json_extract(t.details_json,'$.rawArtifacts.sourcePath')=?4 OR
                  EXISTS (SELECT 1 FROM json_each(t.details_json,'$.arguments') WHERE value=?4))",
            params![recipe.kind, recipe.device_id, recipe.model, recipe.image],
            |r| r.get(0),
        )
        .map_err(err)?
    } else {
        None
    };
    Ok(station.max(native))
}

pub(super) fn merge_duplicates(
    config: &mut Config,
    db: &Connection,
    path: &Path,
) -> Result<bool, String> {
    let mut groups: BTreeMap<(&str, &str), Vec<&Recipe>> = BTreeMap::new();
    for r in config
        .recipes
        .values()
        .filter(|r| config.automatic_recipe(r))
    {
        groups.entry((&r.model, &r.medium)).or_default().push(r);
    }
    let mut merges = Vec::new();
    for mut group in groups.into_values().filter(|g| g.len() > 1) {
        group.sort_by_key(|r| r.automatic_number());
        while let Some((keep, rest)) = group.split_first() {
            let (same, others): (Vec<_>, _) = rest.iter().copied().partition(|r| {
                keep.same_flash_settings(r)
                    && config.templates.get(&keep.name) == config.templates.get(&r.name)
            });
            if !same.is_empty() {
                merges.push((
                    keep.name.clone(),
                    same.iter().map(|r| r.name.clone()).collect::<Vec<_>>(),
                ));
            }
            group = others;
        }
    }
    if merges.is_empty() {
        return Ok(false);
    }
    let history = path.with_file_name("workbench.sqlite");
    let workbench = if history.is_file() {
        Some(Connection::open_with_flags(history, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?)
    } else {
        None
    };
    for (keep, aliases) in merges {
        // Old profiles have no last-used field. Prefer successful jobs; when history
        // has been cleared, retain the selected default, then the original name.
        let mut latest = &keep;
        let mut best = None;
        for name in std::iter::once(&keep).chain(&aliases) {
            let score = (
                last_success(&config.recipes[name], db, workbench.as_ref())?,
                config.ports.values().any(|p| p.selected == *name),
            );
            if best.is_none_or(|prev| score > prev) {
                best = Some(score);
                latest = name;
            }
        }
        let recent = config.recipes[latest].clone();
        let canonical = config.recipes.get_mut(&keep).unwrap();
        canonical.use_successful_image(&recent.image, &recent.options);
        for alias in aliases {
            let removed = config.recipes.remove(&alias).unwrap();
            if config.recipes[&keep].chip_model.is_none() {
                config.recipes.get_mut(&keep).unwrap().chip_model = removed.chip_model;
            }
            config.templates.remove(&alias);
            if config.wizard_usb_recipes.remove(&alias) {
                config.wizard_usb_recipes.insert(keep.clone());
            }
            if config.device_flash_grants.remove(&alias) {
                config.device_flash_grants.insert(keep.clone());
            }
            if config.last_product == alias {
                config.last_product.clone_from(&keep);
            }
            for port in config.ports.values_mut() {
                merge_port(port, &keep, &alias);
            }
        }
    }
    Ok(true)
}
