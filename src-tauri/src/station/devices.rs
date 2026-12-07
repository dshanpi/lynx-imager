use super::*;
use crate::workbench::types::FlasherDeviceCandidate;
use rmcp::schemars;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
pub struct UsbIdentity {
    vid: u16,
    pid: u16,
    mode: String,
    chip: String,
}

impl UsbIdentity {
    pub(super) fn from_scan(dev: &FlasherDeviceCandidate) -> Self {
        Self {
            vid: dev.vid,
            pid: dev.pid,
            mode: dev.mode.clone(),
            chip: dev.chip.clone(),
        }
    }

    fn identifies(&self, recipe: &Recipe) -> bool {
        // Some boot ROMs report only the vendor (for example Allwinner FEL).
        // Such devices can be reviewed locally but cannot prove a model to MCP.
        let normalize = |s: &str| {
            s.chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_ascii_lowercase()
        };
        let chip = normalize(&self.chip);
        let model = normalize(&recipe.model);
        !chip.is_empty()
            && chip.bytes().any(|b| b.is_ascii_digit())
            && (chip == model || (recipe.kind == "uuu" && model.strip_prefix('i') == Some(&chip)))
    }

    fn compatible(&self, recipe: &Recipe, row: &Candidate) -> bool {
        if row.batch_eligible || recipe.kind != "openrockcli" {
            return row.batch_eligible;
        }
        if self.vid != 0x2207
            || !matches!(
                self.mode.to_ascii_lowercase().as_str(),
                "loader" | "maskrom"
            )
        {
            return false;
        }
        // A saved board name can be an alias such as "RK3588-EVB1" or "DshanPI-A1".
        // The ROM identifies the SoC. Board variants still require local review.
        let rk_tokens = |s: &str| {
            s.split(|c: char| !c.is_ascii_alphanumeric())
                .map(str::to_ascii_lowercase)
                .filter(|t| {
                    (t.starts_with("rk") || t.starts_with("rv"))
                        && t.as_bytes().get(2).is_some_and(u8::is_ascii_digit)
                })
                .collect::<Vec<_>>()
        };
        let expected = rk_tokens(&recipe.model);
        let reported = rk_tokens(&self.chip);
        expected.is_empty() || expected.iter().any(|t| reported.contains(t))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, schemars::JsonSchema)]
pub struct LiveTarget {
    pub(super) key: String,
    pub(super) physical: String,
    #[serde(flatten)]
    identity: UsbIdentity,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceChoice {
    target: LiveTarget,
    label: String,
    location: String,
    model_verified: bool,
}

fn choices(recipe: &Recipe, found: &[Candidate]) -> Vec<DeviceChoice> {
    found
        .iter()
        .filter_map(|row| {
            let identity = row.identity.as_ref()?;
            if !identity.compatible(recipe, row) {
                return None;
            }
            Some(DeviceChoice {
                target: LiveTarget {
                    key: row.key.clone(),
                    physical: row.physical.clone(),
                    identity: identity.clone(),
                },
                label: row.label.clone(),
                location: topology::usb_chain(&row.physical)
                    .map(|chain| {
                        format!(
                            "USB {}",
                            chain
                                .iter()
                                .map(u8::to_string)
                                .collect::<Vec<_>>()
                                .join(".")
                        )
                    })
                    .unwrap_or_else(|| row.key.clone()),
                model_verified: identity.identifies(recipe),
            })
        })
        .collect()
}

impl LiveTarget {
    pub(super) fn validate(
        &self,
        recipe: &Recipe,
        found: &[Candidate],
        agent: bool,
    ) -> Result<(), String> {
        let mut matching = found
            .iter()
            .filter(|row| row.key == self.key || row.physical == self.physical);
        let row = matching.next().ok_or("所选设备已断开，请重新检测")?;
        if matching.next().is_some()
            || row.key != self.key
            || row.physical != self.physical
            || !self.identity.compatible(recipe, row)
            || row.identity.as_ref() != Some(&self.identity)
        {
            return Err("设备、下载模式或 USB 位置已变化，请重新选择".into());
        }
        if agent && !self.identity.identifies(recipe) {
            return Err(
                "下载设备未报告匹配的芯片型号，请在软件中核对设备或使用已单独授权的固定接线".into(),
            );
        }
        Ok(())
    }
}

#[tauri::command]
pub async fn station_device_scan(
    app: AppHandle,
    product: String,
) -> Result<Vec<DeviceChoice>, String> {
    let recipe = lock(&app)?
        .config
        .recipes
        .get(&product)
        .cloned()
        .ok_or("烧录配置不存在")?;
    if recipe.kind == "card" {
        return Err("读卡器请通过固定接线选择".into());
    }
    tauri::async_runtime::spawn_blocking(move || Ok(choices(&recipe, &discover(&app, &recipe)?)))
        .await
        .map_err(err)?
}

#[tauri::command]
pub fn station_device_grant(app: AppHandle, recipe: Recipe, enabled: bool) -> Result<(), String> {
    let mut s = lock(&app)?;
    if recipe.kind == "card" || s.config.recipes.get(&recipe.name) != Some(&recipe) {
        return Err("配置已更改，请重新核对".into());
    }
    let mut c = s.config.clone();
    if enabled {
        c.device_flash_grants.insert(recipe.name);
    } else {
        c.device_flash_grants.remove(&recipe.name);
    }
    s.save(c)?;
    drop(s);
    activity_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn station_device_flash(
    app: AppHandle,
    recipe: Recipe,
    target: LiveTarget,
    image: Option<String>,
) -> Result<String, String> {
    execute::submit_device(&app, recipe, target, image, "manual", None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choose_one_of_two_online_boards_and_recheck_before_writing() {
        let recipe: Recipe = serde_json::from_value(json!({"name":"Android","model":"RK3576",
            "kind":"openrockcli","medium":"eMMC","image":"image.img","options":{}}))
        .unwrap();
        let row = |key: &str, chip: &str, mode: &str| {
            let usb: FlasherDeviceCandidate = serde_json::from_value(json!({
                "key":key,"flasherKind":"openrockcli","bus":0,"port":key,"vid":0x2207,
                "pid":0x350e,"mode":mode,"chip":chip
            }))
            .unwrap();
            Candidate {
                key: key.into(),
                physical: format!("location:{key}"),
                label: chip.into(),
                identity: Some(UsbIdentity::from_scan(&usb)),
                batch_eligible: batch::supports_target(&recipe, &usb),
                card: None,
            }
        };
        let found = vec![
            row("9.1", "RK3576", "maskrom"),
            row("9.2", "RK3576", "loader"),
            row("9.3", "RK3568", "loader"),
        ];
        let listed = choices(&recipe, &found);
        assert_eq!(listed.len(), 2);
        let second = &listed[1].target;
        assert_eq!(second.key, "9.2");
        assert!(second.validate(&recipe, &found, true).is_ok());
        assert!(second.validate(&recipe, &found[..1], true).is_err());
        for replacement in [
            row("9.2", "RK3568", "loader"),
            row("9.2", "RK3576", "maskrom"),
        ] {
            assert!(second.validate(&recipe, &[replacement], true).is_err());
        }
        assert!(second
            .validate(&recipe, &[found[1].clone(), found[1].clone()], true)
            .is_err());
        let generic = vec![row("9.2", "Rockchip", "loader")];
        let choice = &choices(&recipe, &generic)[0];
        assert!(!choice.model_verified);
        assert!(choice.target.validate(&recipe, &generic, true).is_err());
    }
}
