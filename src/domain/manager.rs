use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use super::device::{
    BatteryInfo, ChargingState, ConnectionKind, Device, DeviceActionState, DeviceCategory, DeviceId,
};

/// Commands sent from the UI to the background device service.
#[derive(Debug, Clone)]
pub enum DeviceCommand {
    RefreshAll,
    ConnectBluetooth { id: DeviceId, object_path: String },
    DisconnectBluetooth { id: DeviceId, object_path: String },
    ForgetWired { id: DeviceId },
}

/// Immutable snapshot delivered to the UI whenever device state changes.
#[derive(Debug, Clone)]
pub struct DeviceSnapshot {
    pub devices: Vec<Device>,
    pub warnings: Vec<String>,
    pub last_updated: SystemTime,
}

impl Default for DeviceSnapshot {
    fn default() -> Self {
        Self {
            devices: Vec::new(),
            warnings: Vec::new(),
            last_updated: SystemTime::now(),
        }
    }
}

/// Merge device lists from BlueZ, UPower, 2.4 GHz HID, and wired USB backends into a
/// deduplicated, deterministically sorted list.
pub fn merge_sources(
    bluez_devices: Vec<Device>,
    upower_devices: Vec<Device>,
    hid_devices: Vec<Device>,
    wired_devices: Vec<Device>,
    pending_actions: &HashMap<DeviceId, DeviceActionState>,
) -> Vec<Device> {
    let mut merged: Vec<Device> = Vec::new();
    let mut mac_to_index: HashMap<String, usize> = HashMap::new();

    for device in bluez_devices {
        if let Some(mac) = device.connection.bluetooth_mac() {
            mac_to_index.insert(mac, merged.len());
        }
        merged.push(device);
    }

    for upower_dev in upower_devices {
        if let Some(mac) = upower_dev.connection.bluetooth_mac()
            && let Some(&existing_idx) = mac_to_index.get(&mac)
        {
            enrich_from_upower(&mut merged[existing_idx], &upower_dev);
            continue;
        }
        merged.push(upower_dev);
    }

    let mut vid_pid_to_index: HashMap<(u16, u16), usize> = HashMap::new();
    for hid_dev in hid_devices {
        if let ConnectionKind::Wireless24Ghz { vid, pid, .. } = hid_dev.connection {
            if let Some(&existing_idx) = vid_pid_to_index.get(&(vid, pid)) {
                if !merged[existing_idx].battery.has_reading() && hid_dev.battery.has_reading() {
                    merged[existing_idx] = hid_dev;
                }
                continue;
            }
            vid_pid_to_index.insert((vid, pid), merged.len());
        }
        merged.push(hid_dev);
    }

    let mut seen_wired_ids: HashSet<DeviceId> = HashSet::new();
    for wired_dev in wired_devices {
        // Never duplicate a USB dongle already handled by a 2.4 GHz wireless driver.
        if let Some(vp) = wired_dev.connection.usb_vid_pid()
            && vid_pid_to_index.contains_key(&vp)
        {
            continue;
        }
        if seen_wired_ids.insert(wired_dev.id.clone()) {
            merged.push(wired_dev);
        }
    }

    for device in &mut merged {
        if let Some(&action) = pending_actions.get(&device.id) {
            device.action_state = action;
        }
    }

    merged.sort_by(|a, b| {
        sort_group_rank(a)
            .cmp(&sort_group_rank(b))
            .then_with(|| {
                transport_sort_rank(&a.connection).cmp(&transport_sort_rank(&b.connection))
            })
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
    });

    merged
}

/// Primary ordering:
/// 0: Connected wireless with battery telemetry
/// 1: Connected wireless without battery telemetry
/// 2: Connected wired USB peripherals
/// 3: Standby / disconnected wireless peripherals
/// 4: Disconnected wired USB history (lowest priority)
fn sort_group_rank(d: &Device) -> u8 {
    match (d.connected, d.is_wired(), d.battery.has_reading()) {
        (true, false, true) => 0,
        (true, false, false) => 1,
        (true, true, _) => 2,
        (false, false, _) => 3,
        (false, true, _) => 4,
    }
}

fn transport_sort_rank(connection: &ConnectionKind) -> u8 {
    match connection {
        ConnectionKind::Wireless24Ghz { .. } => 0,
        ConnectionKind::Bluetooth { .. } => 1,
        ConnectionKind::SystemPowerSupply { .. } => 2,
        ConnectionKind::WiredUsb { .. } => 3,
    }
}

fn enrich_from_upower(target: &mut Device, upower: &Device) {
    if target.category == DeviceCategory::Other && upower.category != DeviceCategory::Other {
        target.category = upower.category;
    }

    match (&mut target.battery, &upower.battery) {
        (BatteryInfo::Unavailable { .. }, reading) if reading.has_reading() => {
            target.battery = reading.clone();
        }
        (
            BatteryInfo::Single {
                charging: target_charging,
                ..
            },
            BatteryInfo::Single {
                charging: upower_charging,
                ..
            },
        ) if *target_charging == ChargingState::Unknown
            && *upower_charging != ChargingState::Unknown =>
        {
            *target_charging = *upower_charging;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bt_device(mac: &str, name: &str, connected: bool, battery: BatteryInfo) -> Device {
        Device {
            id: DeviceId::bluetooth(mac),
            name: name.to_string(),
            category: DeviceCategory::Earbuds,
            connection: ConnectionKind::Bluetooth {
                address: mac.to_string(),
                object_path: format!("/org/bluez/hci0/dev_{}", mac.replace(':', "_")),
            },
            connected,
            battery,
            supports_bluetooth_toggle: true,
            action_state: DeviceActionState::Idle,
            note: None,
        }
    }

    fn sample_wired_device(vid: u16, pid: u16, name: &str, connected: bool) -> Device {
        Device {
            id: DeviceId::wired_usb(vid, pid),
            name: name.to_string(),
            category: DeviceCategory::Microphone,
            connection: ConnectionKind::WiredUsb { vid, pid },
            connected,
            battery: BatteryInfo::Wired,
            supports_bluetooth_toggle: false,
            action_state: DeviceActionState::Idle,
            note: None,
        }
    }

    #[test]
    fn deduplicates_upower_entry_matching_bluez_mac_and_enriches_battery() {
        let bt = vec![sample_bt_device(
            "24:B2:31:83:99:20",
            "Xiaomi OpenWear Stereo Pro",
            true,
            BatteryInfo::unavailable("No battery reported"),
        )];
        let upower = vec![Device {
            id: DeviceId::upower("/org/freedesktop/UPower/devices/headset_dev_24_B2_31_83_99_20"),
            name: "Xiaomi OpenWear Stereo Pro".to_string(),
            category: DeviceCategory::Headset,
            connection: ConnectionKind::SystemPowerSupply {
                native_path: "/org/bluez/hci0/dev_24_B2_31_83_99_20".to_string(),
            },
            connected: true,
            battery: BatteryInfo::Single {
                percentage: 40,
                charging: ChargingState::Discharging,
            },
            supports_bluetooth_toggle: false,
            action_state: DeviceActionState::Idle,
            note: None,
        }];

        let merged = merge_sources(bt, upower, Vec::new(), Vec::new(), &HashMap::new());
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].battery.primary_percentage(), Some(40));
        assert!(merged[0].supports_bluetooth_toggle);
    }

    #[test]
    fn sorts_connected_wireless_then_connected_wired_then_offline_wireless_then_offline_wired() {
        let bt = vec![
            sample_bt_device(
                "AA:BB:CC:DD:EE:01",
                "Offline Headphones",
                false,
                BatteryInfo::unavailable("Disconnected"),
            ),
            sample_bt_device(
                "24:B2:31:83:99:20",
                "Xiaomi OpenWear Stereo Pro",
                true,
                BatteryInfo::Single {
                    percentage: 40,
                    charging: ChargingState::Unknown,
                },
            ),
        ];
        let hid = vec![
            Device {
                id: DeviceId::wireless_24ghz(0x2dc8, 0x5201),
                name: "8BitDo Retro Keyboard".to_string(),
                category: DeviceCategory::Keyboard,
                connection: ConnectionKind::Wireless24Ghz {
                    vid: 0x2dc8,
                    pid: 0x5201,
                    hidraw_path: Some("/dev/hidraw4".to_string()),
                },
                connected: true,
                battery: BatteryInfo::unavailable("No 2.4 GHz battery telemetry"),
                supports_bluetooth_toggle: false,
                action_state: DeviceActionState::Idle,
                note: None,
            },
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
                    percentage: 78,
                    charging: ChargingState::Discharging,
                },
                supports_bluetooth_toggle: false,
                action_state: DeviceActionState::Idle,
                note: None,
            },
        ];
        let wired = vec![
            sample_wired_device(0x14ed, 0x1012, "Old Wired Webcam", false),
            sample_wired_device(0x14ed, 0x1013, "Shure MV7+", true),
            // Duplicate VID:PID of MCHOSE 2.4 GHz dongle must be filtered out:
            sample_wired_device(0x5253, 0x1021, "MCHOSE A7 Pro USB", true),
        ];

        let merged = merge_sources(bt, Vec::new(), hid, wired, &HashMap::new());
        let names: Vec<&str> = merged.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "MCHOSE A7 Pro",
                "Xiaomi OpenWear Stereo Pro",
                "8BitDo Retro Keyboard",
                "Shure MV7+",
                "Offline Headphones",
                "Old Wired Webcam",
            ]
        );
    }

    #[test]
    fn overlays_pending_action_state() {
        let id = DeviceId::bluetooth("24:B2:31:83:99:20");
        let bt = vec![sample_bt_device(
            "24:B2:31:83:99:20",
            "Xiaomi OpenWear Stereo Pro",
            true,
            BatteryInfo::Single {
                percentage: 40,
                charging: ChargingState::Unknown,
            },
        )];
        let mut pending = HashMap::new();
        pending.insert(id, DeviceActionState::Disconnecting);

        let merged = merge_sources(bt, Vec::new(), Vec::new(), Vec::new(), &pending);
        assert_eq!(merged[0].action_state, DeviceActionState::Disconnecting);
    }
}
