use std::time::Duration;

use anyhow::Result;

use super::HidDeviceDriver;
use crate::backend::hid::transport::{HidTransport, HidrawNode};
use crate::domain::{
    BatteryInfo, ChargingState, ConnectionKind, Device, DeviceActionState, DeviceCategory, DeviceId,
};

const EIGHTBITDO_VID: u16 = 0x2DC8;
const PID_RETRO_KEYBOARD: u16 = 0x5201;
const PID_RETRO_R8_MOUSE: u16 = 0x5206;
const PID_ULTIMATE_2: u16 = 0x6013;

/// Driver for 8BitDo wireless devices exposing the `0xFFA0` vendor HID protocol
/// (such as the 8BitDo Ultimate 2 receiver `2dc8:6013`).
pub struct EightBitDoUltimateDriver;

impl EightBitDoUltimateDriver {
    pub fn parse_battery_reply(resp: &[u8]) -> Option<u8> {
        if resp.len() < 6 || resp[0] != 0x02 {
            return None;
        }
        // Standard 0xFFA0 reply layout: `02 04 <len> 0A <pct> ...` or `02 04 <len> 0A <flags> <pct>`
        if resp[1] == 0x04 && resp[3] == 0x0A {
            if resp[4] <= 100 {
                return Some(resp[4]);
            }
            if resp[5] <= 100 {
                return Some(resp[5]);
            }
        }
        None
    }
}

impl HidDeviceDriver for EightBitDoUltimateDriver {
    fn driver_name(&self) -> &'static str {
        "8bitdo-ffa0"
    }

    fn matches(&self, node: &HidrawNode) -> bool {
        node.is_usb()
            && node.vid == EIGHTBITDO_VID
            && node.descriptor.has_usage_page(0xFFA0)
            && node.descriptor.has_report_id(0x81)
    }

    fn query(&self, node: &HidrawNode, transport: &mut dyn HidTransport) -> Result<Device> {
        let name = match node.pid {
            PID_ULTIMATE_2 => "8BitDo Ultimate 2".to_string(),
            _ => node.name.clone(),
        };
        let id = DeviceId::wireless_24ghz(node.vid, node.pid);
        let connection = ConnectionKind::Wireless24Ghz {
            vid: node.vid,
            pid: node.pid,
            hidraw_path: Some(node.dev_path.to_string_lossy().to_string()),
        };

        let mut req = [0u8; 64];
        req[0] = 0x81;
        req[1] = 0x04;
        req[2] = 0x0A;
        let _ = transport.write_report(&req);

        let mut buf = [0u8; 64];
        let reading = match transport.read_report(&mut buf, Duration::from_millis(250))? {
            Some(n) => Self::parse_battery_reply(&buf[..n]),
            None => None,
        };

        let (connected, battery, note) = match reading {
            Some(percentage) => (
                true,
                BatteryInfo::Single {
                    percentage,
                    charging: ChargingState::Unknown,
                },
                None,
            ),
            None => (
                false,
                BatteryInfo::unavailable("Controller asleep / standby"),
                Some("2.4 GHz receiver active".to_string()),
            ),
        };

        Ok(Device {
            id,
            name,
            category: DeviceCategory::Gamepad,
            connection,
            connected,
            battery,
            supports_bluetooth_toggle: false,
            action_state: DeviceActionState::Idle,
            note,
        })
    }

    fn fallback_device(&self, node: &HidrawNode, reason: String) -> Device {
        Device {
            id: DeviceId::wireless_24ghz(node.vid, node.pid),
            name: if node.pid == PID_ULTIMATE_2 {
                "8BitDo Ultimate 2".to_string()
            } else {
                node.name.clone()
            },
            category: DeviceCategory::Gamepad,
            connection: ConnectionKind::Wireless24Ghz {
                vid: node.vid,
                pid: node.pid,
                hidraw_path: Some(node.dev_path.to_string_lossy().to_string()),
            },
            connected: false,
            battery: BatteryInfo::unavailable(reason),
            supports_bluetooth_toggle: false,
            action_state: DeviceActionState::Idle,
            note: Some("Install udev/99-periphery.rules for hidraw access".to_string()),
        }
    }
}

/// Detection-only driver for 8BitDo Retro 2.4 GHz receivers (`2dc8:5201` Retro Keyboard Receiver
/// and `2dc8:5206` Retro R8 Mouse Adapter), whose firmware does not expose a known 2.4 GHz HID
/// battery telemetry command.
pub struct EightBitDoRetroReceiverDriver;

impl EightBitDoRetroReceiverDriver {
    fn metadata(pid: u16) -> Option<(&'static str, DeviceCategory)> {
        match pid {
            PID_RETRO_KEYBOARD => Some(("8BitDo Retro Keyboard", DeviceCategory::Keyboard)),
            PID_RETRO_R8_MOUSE => Some(("8BitDo Retro R8 Mouse", DeviceCategory::Mouse)),
            _ => None,
        }
    }
}

impl HidDeviceDriver for EightBitDoRetroReceiverDriver {
    fn driver_name(&self) -> &'static str {
        "8bitdo-retro-receiver"
    }

    fn matches(&self, node: &HidrawNode) -> bool {
        if !node.is_usb() || node.vid != EIGHTBITDO_VID {
            return false;
        }
        match node.pid {
            PID_RETRO_KEYBOARD => node.descriptor.has_usage_page(0x008C),
            PID_RETRO_R8_MOUSE => node.descriptor.has_usage_page(0xFF00),
            _ => false,
        }
    }

    fn requires_io(&self) -> bool {
        false
    }

    fn query(&self, node: &HidrawNode, _transport: &mut dyn HidTransport) -> Result<Device> {
        Ok(self.fallback_device(node, "No 2.4 GHz battery telemetry".to_string()))
    }

    fn fallback_device(&self, node: &HidrawNode, reason: String) -> Device {
        let (name, category) =
            Self::metadata(node.pid).unwrap_or(("8BitDo 2.4 GHz Receiver", DeviceCategory::Other));
        Device {
            id: DeviceId::wireless_24ghz(node.vid, node.pid),
            name: name.to_string(),
            category,
            connection: ConnectionKind::Wireless24Ghz {
                vid: node.vid,
                pid: node.pid,
                hidraw_path: Some(node.dev_path.to_string_lossy().to_string()),
            },
            connected: true,
            battery: BatteryInfo::unavailable(reason),
            supports_bluetooth_toggle: false,
            action_state: DeviceActionState::Idle,
            note: Some("2.4 GHz receiver detected (battery via LED / BT mode)".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_8bitdo_ffa0_battery_reply() {
        let mut resp = [0u8; 64];
        resp[0] = 0x02;
        resp[1] = 0x04;
        resp[2] = 0x03;
        resp[3] = 0x0A;
        resp[4] = 85;
        assert_eq!(
            EightBitDoUltimateDriver::parse_battery_reply(&resp),
            Some(85)
        );
    }
}
