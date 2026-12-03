use super::{err, lock, topology, vendor, Config, Port};
use serde::Serialize;
use tauri::AppHandle;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlinePort {
    physical: String,
    location: String,
    name: Option<String>,
    vendor: &'static str,
    model: Option<String>,
}

fn matches(port: &Port, location: &str) -> bool {
    if !port.physical.is_empty() {
        return port.physical.eq_ignore_ascii_case(location);
    }
    // Older entries can have only a backend selector. Match full paths, never just a hub tail.
    port.routes
        .values()
        .chain(port.factory_routes.values())
        .any(|key| {
            key.eq_ignore_ascii_case(location)
                || key.split_once(':').is_some_and(|(_, path)| {
                    path.to_ascii_lowercase().contains("#usb(")
                        && location
                            .strip_prefix("location:")
                            .is_some_and(|p| path.eq_ignore_ascii_case(p))
                })
        })
}

fn describe(node: topology::DetectedPort, config: &Config) -> Option<OnlinePort> {
    let binding = config
        .ports
        .iter()
        .find(|(_, port)| node.locations.iter().any(|path| matches(port, path)));
    let recipe = binding.and_then(|(_, port)| config.recipes.get(&port.selected));
    if node.vendor == "card"
        && !binding.is_some_and(|(_, port)| {
            port.routes
                .keys()
                .chain(port.factory_routes.keys())
                .any(|name| config.recipes.get(name).is_some_and(|r| r.kind == "card"))
        })
    {
        return None;
    }
    let physical = node.locations.first()?.to_owned();
    let location = topology::usb_chain(&physical)
        .map(|chain| {
            chain
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(".")
        })
        .unwrap_or_else(|| physical.trim_start_matches("location:libusb:").to_owned());
    Some(OnlinePort {
        physical,
        location,
        name: binding.map(|(name, _)| name.clone()),
        vendor: node.vendor,
        model: recipe
            .filter(|r| {
                r.kind == "card" && node.vendor == "card"
                    || vendor(&r.kind).ok() == Some(node.vendor)
            })
            .map(|r| r.model.clone()),
    })
}

#[tauri::command]
pub async fn station_online_ports(app: AppHandle) -> Result<Vec<OnlinePort>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let check_storage = lock(&app)?
            .config
            .recipes
            .values()
            .any(|r| r.kind == "card");
        let devices = topology::detected_ports(check_storage)?;
        let station = lock(&app)?;
        Ok(devices
            .into_iter()
            .filter_map(|d| describe(d, &station.config))
            .collect())
    })
    .await
    .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn online_identity_uses_the_full_location_and_live_vendor() {
        let physical = "location:pciroot(0)#usbroot(0)#usb(9)#usb(2)";
        let config = serde_json::from_value(json!({
            "ports":{"二号工位":{"physical":physical,"selected":"RK","routes":{"RK":"0:rock"},
                "enabled":false,"agentFlash":false,"agentBind":false}},
            "recipes":{"RK":{"name":"RK","model":"RK3576","kind":"openrockcli","medium":"eMMC",
                "image":"image.img","options":{}}},
            "last_product":""
        }))
        .unwrap();
        let device = |path: &str, vendor| topology::DetectedPort {
            locations: vec![path.into()],
            vendor,
        };
        let bound = describe(device(physical, "rockchip"), &config).unwrap();
        assert_eq!(bound.name.as_deref(), Some("二号工位"));
        assert_eq!(bound.model.as_deref(), Some("RK3576"));
        assert_eq!(bound.location, "9.2");
        let other = describe(
            device("location:pciroot(1)#usbroot(0)#usb(9)#usb(2)", "rockchip"),
            &config,
        )
        .unwrap();
        assert!(other.name.is_none());
        assert!(describe(device(physical, "allwinner"), &config)
            .unwrap()
            .model
            .is_none());
        assert!(describe(device(physical, "card"), &config).is_none());
        assert_eq!(
            crate::imager_drivers::download_vendor("2207:350e"),
            Some("rockchip")
        );
        assert_eq!(crate::imager_drivers::download_vendor("2207:0000"), None);
    }
}
