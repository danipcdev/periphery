use serde::Serialize;

use super::device::{BatteryInfo, Device};
use super::manager::DeviceSnapshot;

/// Flat, UI-friendly JSON snapshot emitted by `periphery --json` for bar widgets and scripts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonSnapshot {
    pub active_count: usize,
    pub total_count: usize,
    pub lowest_battery: Option<u8>,
    pub has_low_battery: bool,
    pub warnings: Vec<String>,
    pub devices: Vec<JsonDevice>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonDevice {
    pub id: String,
    pub name: String,
    pub category: &'static str,
    pub glyph: &'static str,
    pub transport: &'static str,
    pub is_wired: bool,
    pub connected: bool,
    pub supports_bluetooth_toggle: bool,
    pub bluetooth_object_path: Option<String>,
    pub battery_kind: &'static str,
    pub percentage: Option<u8>,
    pub left: Option<u8>,
    pub right: Option<u8>,
    pub case: Option<u8>,
    pub charging: bool,
    pub summary: String,
    pub note: Option<String>,
}

impl JsonSnapshot {
    pub fn from_snapshot(snapshot: &DeviceSnapshot) -> Self {
        let active_count = snapshot.devices.iter().filter(|d| d.connected).count();
        let lowest_battery = snapshot
            .devices
            .iter()
            .filter(|d| d.connected)
            .filter_map(|d| d.battery.primary_percentage())
            .min();
        let has_low_battery = lowest_battery.is_some_and(|p| p <= 20);
        let devices = snapshot
            .devices
            .iter()
            .map(JsonDevice::from_device)
            .collect();

        Self {
            active_count,
            total_count: snapshot.devices.len(),
            lowest_battery,
            has_low_battery,
            warnings: snapshot.warnings.clone(),
            devices,
        }
    }
}

impl JsonDevice {
    fn from_device(device: &Device) -> Self {
        let (battery_kind, left, right, case) = match &device.battery {
            BatteryInfo::Single { .. } => ("single", None, None, None),
            BatteryInfo::SplitEarbuds {
                left, right, case, ..
            } => ("split", *left, *right, *case),
            BatteryInfo::Wired => ("wired", None, None, None),
            BatteryInfo::Unavailable { .. } => ("unavailable", None, None, None),
        };

        Self {
            id: device.id.0.clone(),
            name: device.name.clone(),
            category: device.category.as_str(),
            glyph: device.category.glyph(),
            transport: device.connection.short_label(),
            is_wired: device.is_wired(),
            connected: device.connected,
            supports_bluetooth_toggle: device.supports_bluetooth_toggle,
            bluetooth_object_path: device
                .connection
                .bluetooth_object_path()
                .map(ToString::to_string),
            battery_kind,
            percentage: device.battery.primary_percentage(),
            left,
            right,
            case,
            charging: device.battery.charging_state().is_charging(),
            summary: device.battery.format_summary(),
            note: device.note.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;
    use crate::domain::{
        ChargingState, ConnectionKind, DeviceActionState, DeviceCategory, DeviceId,
    };

    #[test]
    fn serializes_split_single_and_wired_devices_to_json_with_low_battery_flag() {
        let snap = DeviceSnapshot {
            devices: vec![
                Device {
                    id: DeviceId::wireless_24ghz(0x5253, 0x1021),
                    name: "MCHOSE A7 Pro".to_string(),
                    category: DeviceCategory::Mouse,
                    connection: ConnectionKind::Wireless24Ghz {
                        vid: 0x5253,
                        pid: 0x1021,
                        hidraw_path: Some("/dev/hidraw2".to_string()),
                    },
                    connected: true,
                    battery: BatteryInfo::Single {
                        percentage: 97,
                        charging: ChargingState::Discharging,
                    },
                    supports_bluetooth_toggle: false,
                    action_state: DeviceActionState::Idle,
                    note: None,
                },
                Device {
                    id: DeviceId::bluetooth("24:B2:31:83:99:20"),
                    name: "Xiaomi OpenWear Stereo Pro".to_string(),
                    category: DeviceCategory::Earbuds,
                    connection: ConnectionKind::Bluetooth {
                        address: "24:B2:31:83:99:20".to_string(),
                        object_path: "/org/bluez/hci0/dev_24_B2_31_83_99_20".to_string(),
                    },
                    connected: true,
                    battery: BatteryInfo::SplitEarbuds {
                        left: Some(75),
                        right: Some(18),
                        case: Some(60),
                        charging: ChargingState::Discharging,
                    },
                    supports_bluetooth_toggle: true,
                    action_state: DeviceActionState::Idle,
                    note: None,
                },
                Device {
                    id: DeviceId::wired_usb(0x14ed, 0x1013),
                    name: "Shure MV7+".to_string(),
                    category: DeviceCategory::Microphone,
                    connection: ConnectionKind::WiredUsb {
                        vid: 0x14ed,
                        pid: 0x1013,
                    },
                    connected: false,
                    battery: BatteryInfo::Wired,
                    supports_bluetooth_toggle: false,
                    action_state: DeviceActionState::Idle,
                    note: None,
                },
            ],
            warnings: Vec::new(),
            last_updated: SystemTime::now(),
        };

        let json_snap = JsonSnapshot::from_snapshot(&snap);
        assert_eq!(json_snap.active_count, 2);
        assert_eq!(json_snap.lowest_battery, Some(18));
        assert!(json_snap.has_low_battery);
        let serialized = serde_json::to_string(&json_snap).expect("valid json");
        assert!(serialized.contains("\"batteryKind\":\"split\""));
        assert!(serialized.contains("\"batteryKind\":\"wired\""));
        assert!(serialized.contains("\"isWired\":true"));
    }
}
