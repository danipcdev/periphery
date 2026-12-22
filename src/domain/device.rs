use std::fmt;

/// Stable identifier for a peripheral across refreshes and backends.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(pub String);

impl DeviceId {
    pub fn bluetooth(mac: &str) -> Self {
        Self(format!("bt:{}", normalize_mac(mac)))
    }

    pub fn wireless_24ghz(vid: u16, pid: u16) -> Self {
        Self(format!("hid:{vid:04x}:{pid:04x}"))
    }

    pub fn wired_usb(vid: u16, pid: u16) -> Self {
        Self(format!("usb:{vid:04x}:{pid:04x}"))
    }

    pub fn upower(object_path: &str) -> Self {
        Self(format!("upower:{object_path}"))
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Transport used to connect to the peripheral.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionKind {
    Bluetooth {
        address: String,
        object_path: String,
    },
    Wireless24Ghz {
        vid: u16,
        pid: u16,
        hidraw_path: Option<String>,
    },
    WiredUsb {
        vid: u16,
        pid: u16,
    },
    SystemPowerSupply {
        native_path: String,
    },
}

impl ConnectionKind {
    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Bluetooth { .. } => "Bluetooth",
            Self::Wireless24Ghz { .. } => "2.4 GHz",
            Self::WiredUsb { .. } => "USB",
            Self::SystemPowerSupply { .. } => "Wireless",
        }
    }

    pub fn is_wired(&self) -> bool {
        matches!(self, Self::WiredUsb { .. })
    }

    pub fn usb_vid_pid(&self) -> Option<(u16, u16)> {
        match self {
            Self::Wireless24Ghz { vid, pid, .. } | Self::WiredUsb { vid, pid } => {
                Some((*vid, *pid))
            }
            _ => None,
        }
    }

    pub fn bluetooth_mac(&self) -> Option<String> {
        match self {
            Self::Bluetooth { address, .. } => Some(normalize_mac(address)),
            Self::SystemPowerSupply { native_path } => extract_mac_from_str(native_path),
            Self::Wireless24Ghz { .. } | Self::WiredUsb { .. } => None,
        }
    }

    pub fn bluetooth_object_path(&self) -> Option<&str> {
        match self {
            Self::Bluetooth { object_path, .. } => Some(object_path.as_str()),
            _ => None,
        }
    }
}

/// Peripheral form factor used for icons and grouping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeviceCategory {
    Mouse,
    Keyboard,
    Earbuds,
    Headset,
    Microphone,
    Audio,
    Webcam,
    Gamepad,
    Other,
}

impl DeviceCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mouse => "Mouse",
            Self::Keyboard => "Keyboard",
            Self::Earbuds => "Earbuds",
            Self::Headset => "Headset",
            Self::Microphone => "Microphone",
            Self::Audio => "Audio",
            Self::Webcam => "Webcam",
            Self::Gamepad => "Gamepad",
            Self::Other => "Device",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Mouse => "🖱",
            Self::Keyboard => "⌨",
            Self::Earbuds => "🎧",
            Self::Headset => "🎧",
            Self::Microphone => "🎙",
            Self::Audio => "🔊",
            Self::Webcam => "📷",
            Self::Gamepad => "🎮",
            Self::Other => "⚡",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mouse => "mouse",
            Self::Keyboard => "keyboard",
            Self::Earbuds => "earbuds",
            Self::Headset => "headset",
            Self::Microphone => "microphone",
            Self::Audio => "audio",
            Self::Webcam => "webcam",
            Self::Gamepad => "gamepad",
            Self::Other => "other",
        }
    }

    pub fn from_str_name(s: &str) -> Self {
        match s {
            "mouse" => Self::Mouse,
            "keyboard" => Self::Keyboard,
            "earbuds" => Self::Earbuds,
            "headset" => Self::Headset,
            "microphone" => Self::Microphone,
            "audio" => Self::Audio,
            "webcam" => Self::Webcam,
            "gamepad" => Self::Gamepad,
            _ => Self::Other,
        }
    }

    pub fn from_bluez_icon(icon: Option<&str>, name: &str) -> Self {
        let lower_name = name.to_ascii_lowercase();
        if lower_name.contains("earbud")
            || lower_name.contains("openwear")
            || lower_name.contains("airpod")
            || lower_name.contains("buds")
            || lower_name.contains("cetra")
        {
            return Self::Earbuds;
        }
        if let Some(icon) = icon {
            match icon {
                "input-mouse" => return Self::Mouse,
                "input-keyboard" => return Self::Keyboard,
                "input-gaming" => return Self::Gamepad,
                "audio-headset" | "audio-headphones" => return Self::Headset,
                "audio-input-microphone" => return Self::Microphone,
                "camera-web" => return Self::Webcam,
                _ => {}
            }
        }
        if lower_name.contains("mouse") || lower_name.contains("r8") {
            Self::Mouse
        } else if lower_name.contains("keyboard") || lower_name.contains("kbd") {
            Self::Keyboard
        } else if lower_name.contains("controller")
            || lower_name.contains("gamepad")
            || lower_name.contains("ultimate")
        {
            Self::Gamepad
        } else if lower_name.contains("mic")
            || lower_name.contains("mv7")
            || lower_name.contains("yeti")
            || lower_name.contains("podmic")
        {
            Self::Microphone
        } else if lower_name.contains("webcam") || lower_name.contains("camera") {
            Self::Webcam
        } else if lower_name.contains("headset") || lower_name.contains("headphone") {
            Self::Headset
        } else {
            Self::Other
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChargingState {
    #[default]
    Unknown,
    Discharging,
    Charging,
    Full,
}

impl ChargingState {
    pub fn is_charging(self) -> bool {
        matches!(self, Self::Charging)
    }

    pub fn short_suffix(self) -> &'static str {
        match self {
            Self::Charging => " · Charging",
            Self::Full => " · Full",
            Self::Unknown | Self::Discharging => "",
        }
    }
}

/// Battery telemetry reported by a peripheral.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatteryInfo {
    Single {
        percentage: u8,
        charging: ChargingState,
    },
    SplitEarbuds {
        left: Option<u8>,
        right: Option<u8>,
        case: Option<u8>,
        charging: ChargingState,
    },
    Wired,
    Unavailable {
        reason: String,
    },
}

impl BatteryInfo {
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable {
            reason: reason.into(),
        }
    }

    pub fn has_reading(&self) -> bool {
        match self {
            Self::Single { .. } => true,
            Self::SplitEarbuds {
                left, right, case, ..
            } => left.is_some() || right.is_some() || case.is_some(),
            Self::Wired | Self::Unavailable { .. } => false,
        }
    }

    /// Returns the most conservative (lowest active) percentage for color-coding.
    pub fn primary_percentage(&self) -> Option<u8> {
        match self {
            Self::Single { percentage, .. } => Some((*percentage).min(100)),
            Self::SplitEarbuds {
                left, right, case, ..
            } => {
                let active_bud_min = [*left, *right].into_iter().flatten().min();
                active_bud_min.or(*case).map(|p| p.min(100))
            }
            Self::Wired | Self::Unavailable { .. } => None,
        }
    }

    pub fn charging_state(&self) -> ChargingState {
        match self {
            Self::Single { charging, .. } | Self::SplitEarbuds { charging, .. } => *charging,
            Self::Wired | Self::Unavailable { .. } => ChargingState::Unknown,
        }
    }

    pub fn format_summary(&self) -> String {
        match self {
            Self::Single {
                percentage,
                charging,
            } => format!("{}%{}", (*percentage).min(100), charging.short_suffix()),
            Self::SplitEarbuds {
                left,
                right,
                case,
                charging,
            } => {
                let mut parts = Vec::new();
                if let Some(l) = left {
                    parts.push(format!("L {}%", (*l).min(100)));
                }
                if let Some(r) = right {
                    parts.push(format!("R {}%", (*r).min(100)));
                }
                if let Some(c) = case {
                    parts.push(format!("Case {}%", (*c).min(100)));
                }
                if parts.is_empty() {
                    "No battery reading".to_string()
                } else {
                    format!("{}{}", parts.join(" · "), charging.short_suffix())
                }
            }
            Self::Wired => "Wired".to_string(),
            Self::Unavailable { reason } => reason.clone(),
        }
    }
}

/// UI state for in-flight Bluetooth connect/disconnect requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeviceActionState {
    #[default]
    Idle,
    Connecting,
    Disconnecting,
}

/// Unified peripheral representation consumed by both the CLI and GPUI views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub category: DeviceCategory,
    pub connection: ConnectionKind,
    pub connected: bool,
    pub battery: BatteryInfo,
    pub supports_bluetooth_toggle: bool,
    pub action_state: DeviceActionState,
    pub note: Option<String>,
}

impl Device {
    pub fn is_wired(&self) -> bool {
        self.connection.is_wired()
    }
}

/// Normalize a MAC address (`24_b2_31_83_99_20` or `24:b2:31:83:99:20`) to uppercase `XX:XX:...`.
pub fn normalize_mac(raw: &str) -> String {
    raw.trim().replace(['_', '-'], ":").to_ascii_uppercase()
}

/// Extract a MAC address embedded in a BlueZ or UPower object/native path.
pub fn extract_mac_from_str(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    if bytes.len() < 17 {
        return None;
    }
    for start in 0..=(bytes.len() - 17) {
        let slice = &input[start..start + 17];
        if is_mac_like(slice) {
            return Some(normalize_mac(slice));
        }
    }
    None
}

fn is_mac_like(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 17 {
        return false;
    }
    let sep = b[2];
    if !matches!(sep, b':' | b'_' | b'-') {
        return false;
    }
    for (idx, &ch) in b.iter().enumerate() {
        if idx % 3 == 2 {
            if ch != sep {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_extracts_mac_from_upower_and_bluez_paths() {
        assert_eq!(normalize_mac("24_b2_31_83_99_20"), "24:B2:31:83:99:20");
        assert_eq!(
            extract_mac_from_str("/org/bluez/hci0/dev_24_B2_31_83_99_20"),
            Some("24:B2:31:83:99:20".to_string())
        );
        assert_eq!(
            extract_mac_from_str("/org/freedesktop/UPower/devices/headset_dev_24_B2_31_83_99_20"),
            Some("24:B2:31:83:99:20".to_string())
        );
        assert_eq!(extract_mac_from_str("usb-0000:00:14.0-1/input2"), None);
    }

    #[test]
    fn split_earbuds_uses_lowest_active_earbud_for_primary_percentage() {
        let info = BatteryInfo::SplitEarbuds {
            left: Some(80),
            right: Some(35),
            case: Some(95),
            charging: ChargingState::Discharging,
        };
        assert_eq!(info.primary_percentage(), Some(35));
        assert_eq!(info.format_summary(), "L 80% · R 35% · Case 95%");
    }

    #[test]
    fn categorizes_known_user_devices_from_icon_and_name() {
        assert_eq!(
            DeviceCategory::from_bluez_icon(Some("audio-headset"), "Xiaomi OpenWear Stereo Pro"),
            DeviceCategory::Earbuds
        );
        assert_eq!(
            DeviceCategory::from_bluez_icon(Some("input-keyboard"), "8BitDo Retro Keyboard"),
            DeviceCategory::Keyboard
        );
        assert_eq!(
            DeviceCategory::from_bluez_icon(None, "8BitDo Retro R8"),
            DeviceCategory::Mouse
        );
        assert_eq!(
            DeviceCategory::from_bluez_icon(None, "Shure MV7+"),
            DeviceCategory::Microphone
        );
    }
}
