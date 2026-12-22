use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::domain::{
    BatteryInfo, ConnectionKind, Device, DeviceActionState, DeviceCategory, DeviceId,
};

const LINUX_ROOT_HUB_VID: u16 = 0x1D6B;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct KnownWiredRecord {
    vid: u16,
    pid: u16,
    name: String,
    category: String,
}

#[derive(Debug, Clone)]
struct DetectedUsbPeripheral {
    vid: u16,
    pid: u16,
    name: String,
    category: DeviceCategory,
}

/// Discovers wired USB desktop peripherals (keyboards, mice, microphones/audio, webcams, gamepads)
/// from Linux `sysfs` and persists a lightweight history so recently unplugged wired devices can
/// appear at low priority in the full GPUI window.
pub struct WiredUsbBackend {
    sys_usb_root: PathBuf,
    history_path: Option<PathBuf>,
}

impl Default for WiredUsbBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl WiredUsbBackend {
    pub fn new() -> Self {
        Self {
            sys_usb_root: PathBuf::from("/sys/bus/usb/devices"),
            history_path: default_history_path(),
        }
    }

    pub fn with_paths(sys_usb_root: PathBuf, history_path: Option<PathBuf>) -> Self {
        Self {
            sys_usb_root,
            history_path,
        }
    }

    /// Scan currently plugged-in wired USB peripherals (excluding any `(vid, pid)` handled as a
    /// 2.4 GHz wireless receiver), update the persistent history, and return both connected wired
    /// devices and previously seen disconnected wired devices.
    pub fn scan_devices(&self, excluded_wireless_vid_pids: &HashSet<(u16, u16)>) -> Vec<Device> {
        let detected = scan_sysfs_usb(&self.sys_usb_root, excluded_wireless_vid_pids);

        let mut known = self.load_history();
        let before_len = known.len();
        let mut changed = false;

        // Prune any entries now handled by a 2.4 GHz wireless driver.
        known.retain(|&(vid, pid), _| !excluded_wireless_vid_pids.contains(&(vid, pid)));
        if known.len() != before_len {
            changed = true;
        }

        let mut connected_keys = HashSet::new();
        let mut devices = Vec::new();

        for item in detected {
            let key = (item.vid, item.pid);
            if !connected_keys.insert(key) {
                continue;
            }
            let rec = KnownWiredRecord {
                vid: item.vid,
                pid: item.pid,
                name: item.name.clone(),
                category: item.category.as_str().to_string(),
            };
            if known.get(&key) != Some(&rec) {
                known.insert(key, rec);
                changed = true;
            }
            devices.push(build_wired_device(
                item.vid,
                item.pid,
                item.name,
                item.category,
                true,
            ));
        }

        for (&(vid, pid), rec) in &known {
            if connected_keys.contains(&(vid, pid)) {
                continue;
            }
            let category = DeviceCategory::from_str_name(&rec.category);
            devices.push(build_wired_device(
                vid,
                pid,
                rec.name.clone(),
                category,
                false,
            ));
        }

        if changed {
            self.save_history(&known);
        }

        devices
    }

    /// Remove a remembered wired device from the persistent history file.
    pub fn forget(&self, id: &DeviceId) {
        let Some(key) = parse_wired_id(id) else {
            return;
        };
        let mut known = self.load_history();
        if known.remove(&key).is_some() {
            self.save_history(&known);
        }
    }

    fn load_history(&self) -> BTreeMap<(u16, u16), KnownWiredRecord> {
        let Some(path) = &self.history_path else {
            return BTreeMap::new();
        };
        let Ok(contents) = fs::read_to_string(path) else {
            return BTreeMap::new();
        };
        let Ok(records): Result<Vec<KnownWiredRecord>, _> = serde_json::from_str(&contents) else {
            debug!("Ignoring unreadable wired history at {}", path.display());
            return BTreeMap::new();
        };
        records.into_iter().map(|r| ((r.vid, r.pid), r)).collect()
    }

    fn save_history(&self, known: &BTreeMap<(u16, u16), KnownWiredRecord>) {
        let Some(path) = &self.history_path else {
            return;
        };
        if let Some(parent) = path.parent()
            && let Err(err) = fs::create_dir_all(parent)
        {
            warn!(
                "Could not create state directory {}: {err}",
                parent.display()
            );
            return;
        }
        let records: Vec<&KnownWiredRecord> = known.values().collect();
        match serde_json::to_string_pretty(&records) {
            Ok(json) => {
                if let Err(err) = fs::write(path, json) {
                    warn!("Could not write wired history {}: {err}", path.display());
                }
            }
            Err(err) => warn!("Could not serialize wired history: {err}"),
        }
    }
}

fn default_history_path() -> Option<PathBuf> {
    if let Ok(state) = env::var("XDG_STATE_HOME")
        && !state.is_empty()
    {
        return Some(PathBuf::from(state).join("periphery/known_wired.json"));
    }
    let home = env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".local/state/periphery/known_wired.json"))
}

fn parse_wired_id(id: &DeviceId) -> Option<(u16, u16)> {
    let rest = id.0.strip_prefix("usb:")?;
    let (vid_s, pid_s) = rest.split_once(':')?;
    let vid = u16::from_str_radix(vid_s, 16).ok()?;
    let pid = u16::from_str_radix(pid_s, 16).ok()?;
    Some((vid, pid))
}

fn build_wired_device(
    vid: u16,
    pid: u16,
    name: String,
    category: DeviceCategory,
    connected: bool,
) -> Device {
    Device {
        id: DeviceId::wired_usb(vid, pid),
        name,
        category,
        connection: ConnectionKind::WiredUsb { vid, pid },
        connected,
        battery: BatteryInfo::Wired,
        supports_bluetooth_toggle: false,
        action_state: DeviceActionState::Idle,
        note: None,
    }
}

fn scan_sysfs_usb(
    sys_usb_root: &Path,
    excluded_vid_pids: &HashSet<(u16, u16)>,
) -> Vec<DetectedUsbPeripheral> {
    let Ok(entries) = fs::read_dir(sys_usb_root) else {
        return Vec::new();
    };
    let mut detected = Vec::new();

    for entry in entries.flatten() {
        let dev_dir = entry.path();
        let Some(vid) = read_hex_u16(dev_dir.join("idVendor")) else {
            continue;
        };
        let Some(pid) = read_hex_u16(dev_dir.join("idProduct")) else {
            continue;
        };
        if vid == LINUX_ROOT_HUB_VID || excluded_vid_pids.contains(&(vid, pid)) {
            continue;
        }

        let device_class = read_hex_u8(dev_dir.join("bDeviceClass")).unwrap_or(0);
        let interfaces = read_usb_interfaces(&dev_dir);
        let has_joystick = dir_has_joystick_child(&dev_dir);
        let mfg = read_trimmed(dev_dir.join("manufacturer")).unwrap_or_default();
        let prod = read_trimmed(dev_dir.join("product")).unwrap_or_default();
        let display_name = format_usb_name(&mfg, &prod, vid, pid);

        let Some(category) =
            classify_usb_peripheral(device_class, &interfaces, has_joystick, &display_name)
        else {
            continue;
        };

        detected.push(DetectedUsbPeripheral {
            vid,
            pid,
            name: display_name,
            category,
        });
    }

    detected
}

/// Classify a USB device from its `bDeviceClass` and interface `(class, subclass, protocol)`
/// triples. Returns `None` for non-peripheral system hardware (hubs, Bluetooth adapters, storage,
/// motherboard RGB controllers, AIO liquid coolers).
pub fn classify_usb_peripheral(
    device_class: u8,
    interfaces: &[(u8, u8, u8)],
    has_joystick: bool,
    name: &str,
) -> Option<DeviceCategory> {
    // Reject USB hubs (0x09) and Wireless/Bluetooth controllers (0xE0).
    if matches!(device_class, 0x09 | 0xE0) {
        return None;
    }
    if interfaces
        .iter()
        .any(|&(cls, _, _)| matches!(cls, 0x09 | 0xE0))
    {
        return None;
    }

    let lower = name.to_ascii_lowercase();
    let has_keyboard = interfaces
        .iter()
        .any(|&(cls, sub, proto)| cls == 0x03 && sub == 0x01 && proto == 0x01);
    let has_mouse = interfaces
        .iter()
        .any(|&(cls, sub, proto)| cls == 0x03 && sub == 0x01 && proto == 0x02);
    let has_audio = interfaces.iter().any(|&(cls, _, _)| cls == 0x01);
    let has_video = interfaces
        .iter()
        .any(|&(cls, sub, _)| cls == 0x0E && sub == 0x01);
    let has_xinput = interfaces
        .iter()
        .any(|&(cls, sub, proto)| cls == 0xFF && sub == 0x5D && proto == 0x01);

    if has_xinput || has_joystick {
        return Some(DeviceCategory::Gamepad);
    }
    if has_keyboard && has_mouse {
        if lower.contains("mouse") {
            return Some(DeviceCategory::Mouse);
        }
        return Some(DeviceCategory::Keyboard);
    }
    if has_keyboard {
        return Some(DeviceCategory::Keyboard);
    }
    if has_mouse {
        return Some(DeviceCategory::Mouse);
    }
    if has_video {
        return Some(DeviceCategory::Webcam);
    }
    if has_audio {
        if lower.contains("mic")
            || lower.contains("mv7")
            || lower.contains("shure")
            || lower.contains("yeti")
            || lower.contains("podmic")
            || lower.contains("rode")
            || lower.contains("wave")
            || lower.contains("snowball")
        {
            return Some(DeviceCategory::Microphone);
        }
        if lower.contains("headset")
            || lower.contains("headphone")
            || lower.contains("earbud")
            || lower.contains("cetra")
            || lower.contains("arctis")
            || lower.contains("cloud")
        {
            return Some(DeviceCategory::Headset);
        }
        return Some(DeviceCategory::Audio);
    }

    None
}

fn read_usb_interfaces(dev_dir: &Path) -> Vec<(u8, u8, u8)> {
    let Ok(entries) = fs::read_dir(dev_dir) else {
        return Vec::new();
    };
    let mut ifaces = Vec::new();
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(name_str) = fname.to_str() else {
            continue;
        };
        if !name_str.contains(':') {
            continue;
        }
        let sub = entry.path();
        let Some(cls) = read_hex_u8(sub.join("bInterfaceClass")) else {
            continue;
        };
        let sub_cls = read_hex_u8(sub.join("bInterfaceSubClass")).unwrap_or(0);
        let proto = read_hex_u8(sub.join("bInterfaceProtocol")).unwrap_or(0);
        ifaces.push((cls, sub_cls, proto));
    }
    ifaces
}

fn dir_has_joystick_child(dev_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dev_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let sub = entry.path();
        if !sub.is_dir() {
            continue;
        }
        let input_dir = sub.join("input");
        let Ok(inputs) = fs::read_dir(input_dir) else {
            continue;
        };
        for inp in inputs.flatten() {
            let Ok(children) = fs::read_dir(inp.path()) else {
                continue;
            };
            for child in children.flatten() {
                if child
                    .file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("js"))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn format_usb_name(mfg: &str, prod: &str, vid: u16, pid: u16) -> String {
    let mfg = mfg.trim();
    let prod = prod.trim();
    match (mfg.is_empty(), prod.is_empty()) {
        (false, false) => {
            if prod
                .to_ascii_lowercase()
                .starts_with(&mfg.to_ascii_lowercase())
            {
                prod.to_string()
            } else {
                format!("{mfg} {prod}")
            }
        }
        (true, false) => prod.to_string(),
        (false, true) => format!("{mfg} USB Device"),
        (true, true) => format!("USB Device {vid:04x}:{pid:04x}"),
    }
}

fn read_trimmed(path: PathBuf) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn read_hex_u8(path: PathBuf) -> Option<u8> {
    let raw = read_trimmed(path)?;
    u8::from_str_radix(&raw, 16).ok()
}

fn read_hex_u16(path: PathBuf) -> Option<u16> {
    let raw = read_trimmed(path)?;
    u16::from_str_radix(&raw, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_out_internal_hardware_hubs_coolers_and_bt_adapters() {
        // ASUS AURA MOTHERBOARD (vendor-only HID 03/00/00)
        assert_eq!(
            classify_usb_peripheral(0x00, &[(0x03, 0x00, 0x00)], false, "AURA MOTHERBOARD"),
            None
        );
        // NZXT Kraken AIO cooler (03/00/00)
        assert_eq!(
            classify_usb_peripheral(0x00, &[(0x03, 0x00, 0x00)], false, "NZXT USB Device"),
            None
        );
        // USB Hub (09/00/02)
        assert_eq!(
            classify_usb_peripheral(0x09, &[(0x09, 0x00, 0x02)], false, "USB2.0 Hub"),
            None
        );
        // Bluetooth dongle (e0/01/01)
        assert_eq!(
            classify_usb_peripheral(0xE0, &[(0xE0, 0x01, 0x01)], false, "general adapter"),
            None
        );
        // Flash drive (08/06/50)
        assert_eq!(
            classify_usb_peripheral(0x00, &[(0x08, 0x06, 0x50)], false, "C008 Flash Drive"),
            None
        );
    }

    #[test]
    fn classifies_wired_keyboards_mice_mics_webcams_and_gamepads() {
        assert_eq!(
            classify_usb_peripheral(0x00, &[(0x03, 0x01, 0x01)], false, "Keychron Q1"),
            Some(DeviceCategory::Keyboard)
        );
        assert_eq!(
            classify_usb_peripheral(0x00, &[(0x03, 0x01, 0x02)], false, "Logitech G502"),
            Some(DeviceCategory::Mouse)
        );
        assert_eq!(
            classify_usb_peripheral(
                0x00,
                &[(0x01, 0x01, 0x00), (0x01, 0x02, 0x00), (0x03, 0x00, 0x00)],
                false,
                "Shure MV7+"
            ),
            Some(DeviceCategory::Microphone)
        );
        assert_eq!(
            classify_usb_peripheral(
                0xEF,
                &[(0x0E, 0x01, 0x00), (0x0E, 0x02, 0x00)],
                false,
                "Logitech Brio"
            ),
            Some(DeviceCategory::Webcam)
        );
        assert_eq!(
            classify_usb_peripheral(0xFF, &[(0xFF, 0x5D, 0x01)], false, "Xbox Controller"),
            Some(DeviceCategory::Gamepad)
        );
    }

    #[test]
    fn persists_and_forgets_disconnected_wired_history() {
        let tmp = env::temp_dir().join(format!("periphery-wired-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let history_file = tmp.join("known_wired.json");
        let empty_sys = tmp.join("empty_sys");
        fs::create_dir_all(&empty_sys).unwrap();

        let backend = WiredUsbBackend::with_paths(empty_sys, Some(history_file.clone()));
        let mut initial = BTreeMap::new();
        initial.insert(
            (0x14ED, 0x1013),
            KnownWiredRecord {
                vid: 0x14ED,
                pid: 0x1013,
                name: "Shure MV7+".to_string(),
                category: "microphone".to_string(),
            },
        );
        backend.save_history(&initial);

        let devices = backend.scan_devices(&HashSet::new());
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "Shure MV7+");
        assert!(!devices[0].connected);
        assert!(devices[0].is_wired());

        backend.forget(&DeviceId::wired_usb(0x14ED, 0x1013));
        let after = backend.scan_devices(&HashSet::new());
        assert!(after.is_empty());

        let _ = fs::remove_dir_all(&tmp);
    }
}
