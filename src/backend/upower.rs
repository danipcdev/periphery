use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, Proxy};

use crate::domain::{
    BatteryInfo, ChargingState, ConnectionKind, Device, DeviceActionState, DeviceCategory, DeviceId,
};

const UPOWER_SERVICE: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
const UPOWER_IFACE: &str = "org.freedesktop.UPower";
const UPOWER_DEVICE_IFACE: &str = "org.freedesktop.UPower.Device";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

/// Reads peripheral battery telemetry exposed through UPower and `/sys/class/power_supply`.
#[derive(Clone)]
pub struct UpowerBackend {
    connection: Connection,
}

impl UpowerBackend {
    pub fn new(connection: Connection) -> Self {
        Self { connection }
    }

    pub async fn connect_system() -> Result<Self> {
        let connection = Connection::system()
            .await
            .context("Failed to connect to system D-Bus for UPower")?;
        Ok(Self::new(connection))
    }

    pub async fn list_devices(&self) -> Result<Vec<Device>> {
        let proxy = Proxy::new(&self.connection, UPOWER_SERVICE, UPOWER_PATH, UPOWER_IFACE)
            .await
            .context("Failed to build UPower proxy")?;

        let paths: Vec<OwnedObjectPath> = proxy
            .call("EnumerateDevices", &())
            .await
            .context("Failed to enumerate UPower devices")?;

        let mut devices = Vec::new();
        for path in paths {
            if path.as_str().ends_with("DisplayDevice") {
                continue;
            }
            if let Ok(Some(device)) = self.read_upower_device(path.as_str()).await {
                devices.push(device);
            }
        }
        Ok(devices)
    }

    async fn read_upower_device(&self, object_path: &str) -> Result<Option<Device>> {
        let props_proxy = Proxy::new(&self.connection, UPOWER_SERVICE, object_path, PROPS_IFACE)
            .await
            .with_context(|| {
                format!("Failed to build UPower Properties proxy for {object_path}")
            })?;

        let props: HashMap<String, OwnedValue> = props_proxy
            .call("GetAll", &(UPOWER_DEVICE_IFACE,))
            .await
            .with_context(|| format!("Failed to read UPower properties for {object_path}"))?;

        Ok(parse_upower_properties(object_path, &props))
    }
}

/// Fallback scanner for kernel HID batteries exposed directly under `/sys/class/power_supply`
/// with `scope=Device` (useful if UPower is unavailable).
pub fn read_sysfs_peripheral_batteries() -> Vec<Device> {
    read_sysfs_peripheral_batteries_in(Path::new("/sys/class/power_supply"))
}

fn read_sysfs_peripheral_batteries_in(root: &Path) -> Vec<Device> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut devices = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let scope = read_trimmed(path.join("scope"));
        if scope.as_deref() != Some("Device") {
            continue;
        }
        let dev_type = read_trimmed(path.join("type"));
        if dev_type.as_deref() != Some("Battery") {
            continue;
        }
        let Some(capacity_str) = read_trimmed(path.join("capacity")) else {
            continue;
        };
        let Ok(percentage) = capacity_str.parse::<u8>() else {
            continue;
        };
        let status = read_trimmed(path.join("status")).unwrap_or_default();
        let charging = match status.as_str() {
            "Charging" => ChargingState::Charging,
            "Discharging" => ChargingState::Discharging,
            "Full" => ChargingState::Full,
            _ => ChargingState::Unknown,
        };
        let name = read_trimmed(path.join("model_name"))
            .or_else(|| entry.file_name().to_str().map(ToString::to_string))
            .unwrap_or_else(|| "Wireless Peripheral".to_string());
        let category = DeviceCategory::from_bluez_icon(None, &name);
        let native_path = path.to_string_lossy().to_string();

        devices.push(Device {
            id: DeviceId::upower(&native_path),
            name,
            category,
            connection: ConnectionKind::SystemPowerSupply { native_path },
            connected: true,
            battery: BatteryInfo::Single {
                percentage: percentage.min(100),
                charging,
            },
            supports_bluetooth_toggle: false,
            action_state: DeviceActionState::Idle,
            note: None,
        });
    }
    devices
}

fn read_trimmed(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_upower_properties(
    object_path: &str,
    props: &HashMap<String, OwnedValue>,
) -> Option<Device> {
    let device_type = prop_u32(props, "Type")?;
    let category = upower_peripheral_category(device_type)?;

    let is_present = prop_bool(props, "IsPresent").unwrap_or(true);
    if !is_present {
        return None;
    }

    let percentage = prop_f64(props, "Percentage")?;
    let state = prop_u32(props, "State").unwrap_or(0);
    let charging = map_upower_state(state);

    let model = prop_string(props, "Model").filter(|s| !s.trim().is_empty());
    let vendor = prop_string(props, "Vendor").filter(|s| !s.trim().is_empty());
    let native_path = prop_string(props, "NativePath").unwrap_or_else(|| object_path.to_string());

    let name = match (vendor, model) {
        (Some(v), Some(m)) if !m.to_ascii_lowercase().starts_with(&v.to_ascii_lowercase()) => {
            format!("{v} {m}")
        }
        (_, Some(m)) => m,
        (Some(v), None) => format!("{v} {}", category.label()),
        (None, None) => category.label().to_string(),
    };

    // Prefer more specific category from name (e.g., OpenWear -> Earbuds).
    let refined_category = match category {
        DeviceCategory::Headset | DeviceCategory::Other => {
            let by_name = DeviceCategory::from_bluez_icon(None, &name);
            if by_name != DeviceCategory::Other {
                by_name
            } else {
                category
            }
        }
        other => other,
    };

    let rounded_pct = percentage.clamp(0.0, 100.0).round() as u8;

    Some(Device {
        id: DeviceId::upower(object_path),
        name,
        category: refined_category,
        connection: ConnectionKind::SystemPowerSupply { native_path },
        connected: true,
        battery: BatteryInfo::Single {
            percentage: rounded_pct,
            charging,
        },
        supports_bluetooth_toggle: false,
        action_state: DeviceActionState::Idle,
        note: None,
    })
}

/// Map UPower `UpDeviceKind` enum to a peripheral category, returning `None` for host power
/// supplies (AC adapters, laptop main battery, UPS, monitors).
pub fn upower_peripheral_category(upower_type: u32) -> Option<DeviceCategory> {
    match upower_type {
        5 => Some(DeviceCategory::Mouse),
        6 => Some(DeviceCategory::Keyboard),
        10 => Some(DeviceCategory::Gamepad),
        12 | 14 | 16 => Some(DeviceCategory::Headset),
        13 | 17 | 18 | 19 | 20 | 21 | 22 | 23 | 24 | 25 | 26 | 27 | 28 => {
            Some(DeviceCategory::Other)
        }
        _ => None,
    }
}

pub fn map_upower_state(state: u32) -> ChargingState {
    match state {
        1 | 5 => ChargingState::Charging,
        2 | 6 => ChargingState::Discharging,
        4 => ChargingState::Full,
        _ => ChargingState::Unknown,
    }
}

fn prop_string(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let val = props.get(key)?;
    <&str>::try_from(val).ok().map(ToString::to_string)
}

fn prop_bool(props: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    let val = props.get(key)?;
    bool::try_from(val).ok()
}

fn prop_u32(props: &HashMap<String, OwnedValue>, key: &str) -> Option<u32> {
    let val = props.get(key)?;
    u32::try_from(val).ok()
}

fn prop_f64(props: &HashMap<String, OwnedValue>, key: &str) -> Option<f64> {
    let val = props.get(key)?;
    f64::try_from(val).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    #[test]
    fn skips_host_laptop_battery_and_ac_line_power() {
        assert_eq!(upower_peripheral_category(1), None); // LinePower
        assert_eq!(upower_peripheral_category(2), None); // Main Battery
        assert_eq!(upower_peripheral_category(5), Some(DeviceCategory::Mouse));
        assert_eq!(
            upower_peripheral_category(6),
            Some(DeviceCategory::Keyboard)
        );
        assert_eq!(
            upower_peripheral_category(12),
            Some(DeviceCategory::Headset)
        );
    }

    #[test]
    fn parses_upower_headset_device_properties() {
        let mut props = HashMap::new();
        props.insert(
            "Type".to_string(),
            OwnedValue::try_from(Value::from(12u32)).unwrap(),
        );
        props.insert(
            "IsPresent".to_string(),
            OwnedValue::try_from(Value::from(true)).unwrap(),
        );
        props.insert(
            "Percentage".to_string(),
            OwnedValue::try_from(Value::from(40.0f64)).unwrap(),
        );
        props.insert(
            "State".to_string(),
            OwnedValue::try_from(Value::from(2u32)).unwrap(),
        );
        props.insert(
            "Model".to_string(),
            OwnedValue::try_from(Value::from("Xiaomi OpenWear Stereo Pro")).unwrap(),
        );
        props.insert(
            "NativePath".to_string(),
            OwnedValue::try_from(Value::from("/org/bluez/hci0/dev_24_B2_31_83_99_20")).unwrap(),
        );

        let dev = parse_upower_properties(
            "/org/freedesktop/UPower/devices/headset_dev_24_B2_31_83_99_20",
            &props,
        )
        .expect("should parse UPower headset");

        assert_eq!(dev.name, "Xiaomi OpenWear Stereo Pro");
        assert_eq!(dev.category, DeviceCategory::Earbuds);
        assert_eq!(dev.battery.primary_percentage(), Some(40));
        assert_eq!(dev.battery.charging_state(), ChargingState::Discharging);
        assert_eq!(
            dev.connection.bluetooth_mac(),
            Some("24:B2:31:83:99:20".to_string())
        );
    }
}
