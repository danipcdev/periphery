use std::time::Duration;

use anyhow::Result;

use super::HidDeviceDriver;
use crate::backend::hid::transport::{HidTransport, HidrawNode};
use crate::domain::{
    BatteryInfo, ChargingState, ConnectionKind, Device, DeviceActionState, DeviceCategory, DeviceId,
};

const ASUS_VID: u16 = 0x0B05;
const PID_CETRA_OPEN: u16 = 0x1CAC;
const REPORT_ID_ASUS: u8 = 0xCC;
const PACKET_LEN: usize = 64;
const CMD_GET: u8 = 0x12;

/// Driver for ASUS ROG SpeedNova 2.4 GHz wireless audio dongles (`0x0B05`),
/// including the **ASUS ROG Cetra Open Wireless (`0b05:1cac`)** with split L/R/Case battery levels.
pub struct AsusRogDriver;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsusReading {
    Offline,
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
}

impl AsusRogDriver {
    fn display_name_and_category(node: &HidrawNode) -> (String, DeviceCategory) {
        match node.pid {
            PID_CETRA_OPEN => ("ASUS ROG Cetra Open".to_string(), DeviceCategory::Earbuds),
            0x1AD3 => (
                "ASUS ROG Cetra SpeedNova".to_string(),
                DeviceCategory::Earbuds,
            ),
            0x1AFA | 0x1D41 => ("ASUS ROG Delta II".to_string(), DeviceCategory::Headset),
            0x1B84 => ("ASUS ROG Pelta".to_string(), DeviceCategory::Headset),
            _ => (node.name.clone(), DeviceCategory::Headset),
        }
    }

    pub fn query_cetra_open(transport: &mut dyn HidTransport) -> Result<AsusReading> {
        let Some(bat_resp) = send_and_recv(transport, 0x12)? else {
            return Ok(AsusReading::Offline);
        };
        let Some((left, right, case)) = parse_cetra_open_battery(&bat_resp) else {
            return Ok(AsusReading::Offline);
        };

        let charging = send_and_recv(transport, 0x11)?
            .and_then(|resp| parse_cetra_open_charging(&resp))
            .unwrap_or(ChargingState::Unknown);

        Ok(AsusReading::SplitEarbuds {
            left,
            right,
            case,
            charging,
        })
    }

    pub fn query_standard_headset(transport: &mut dyn HidTransport) -> Result<AsusReading> {
        let Some(bat_resp) = send_and_recv(transport, 0x07)? else {
            return Ok(AsusReading::Offline);
        };
        let Some(percentage) = parse_standard_battery(&bat_resp) else {
            return Ok(AsusReading::Offline);
        };

        let charging = send_and_recv(transport, 0x08)?
            .and_then(|resp| parse_standard_charging(&resp))
            .unwrap_or(ChargingState::Unknown);

        Ok(AsusReading::Single {
            percentage,
            charging,
        })
    }
}

fn send_and_recv(transport: &mut dyn HidTransport, key: u8) -> Result<Option<Vec<u8>>> {
    let mut req = [0u8; PACKET_LEN];
    req[0] = REPORT_ID_ASUS;
    req[1] = CMD_GET;
    req[2] = key;
    transport.write_report(&req)?;

    let mut buf = [0u8; 128];
    for _ in 0..3 {
        match transport.read_report(&mut buf, Duration::from_millis(250))? {
            Some(n) if n >= 5 && buf[0] == REPORT_ID_ASUS => {
                return Ok(Some(buf[..n].to_vec()));
            }
            Some(_) => continue,
            None => return Ok(None),
        }
    }
    Ok(None)
}

fn is_asus_nak(resp: &[u8], expected_key: u8) -> bool {
    if resp.len() >= 3 && resp[1] == 0xFF && resp[2] == 0xAA {
        return true;
    }
    if resp.len() >= 7
        && resp[1] == CMD_GET
        && resp[2] == expected_key
        && resp[5] == 0xFF
        && resp[6] == 0xAA
    {
        return true;
    }
    false
}

/// Parse `cc 12 12 00 00 <left> <right> <case>` from ASUS ROG Cetra Open Wireless.
/// Values > 100 indicate an absent earbud / unavailable case.
/// Returns `None` if firmware returned NAK (`ff aa`) or no valid cells are present.
pub fn parse_cetra_open_battery(resp: &[u8]) -> Option<(Option<u8>, Option<u8>, Option<u8>)> {
    if resp.len() < 8 || resp[0] != REPORT_ID_ASUS || is_asus_nak(resp, 0x12) {
        return None;
    }
    if resp[1] != CMD_GET || resp[2] != 0x12 {
        return None;
    }
    let left = (resp[5] <= 100).then_some(resp[5]);
    let right = (resp[6] <= 100).then_some(resp[6]);
    let case = (resp[7] <= 100).then_some(resp[7]);
    if left.is_none() && right.is_none() && case.is_none() {
        return None;
    }
    Some((left, right, case))
}

/// Parse `cc 12 11 00 00 <flags>` where bit 0 = left charging, bit 1 = right charging.
pub fn parse_cetra_open_charging(resp: &[u8]) -> Option<ChargingState> {
    if resp.len() < 6 || resp[0] != REPORT_ID_ASUS || is_asus_nak(resp, 0x11) {
        return None;
    }
    if resp[1] != CMD_GET || resp[2] != 0x11 {
        return None;
    }
    if (resp[5] & 0x03) != 0 {
        Some(ChargingState::Charging)
    } else {
        Some(ChargingState::Discharging)
    }
}

/// Parse `cc 12 07 00 00 <sleep> <pct>` for ROG Delta II / Pelta / Cetra SpeedNova.
pub fn parse_standard_battery(resp: &[u8]) -> Option<u8> {
    if resp.len() < 7 || resp[0] != REPORT_ID_ASUS || is_asus_nak(resp, 0x07) {
        return None;
    }
    if resp[1] != CMD_GET || resp[2] != 0x07 || resp[6] > 100 {
        return None;
    }
    Some(resp[6])
}

pub fn parse_standard_charging(resp: &[u8]) -> Option<ChargingState> {
    if resp.len() < 6 || resp[0] != REPORT_ID_ASUS || is_asus_nak(resp, 0x08) {
        return None;
    }
    if resp[1] != CMD_GET || resp[2] != 0x08 {
        return None;
    }
    if resp[5] == 1 {
        Some(ChargingState::Charging)
    } else {
        Some(ChargingState::Discharging)
    }
}

impl HidDeviceDriver for AsusRogDriver {
    fn driver_name(&self) -> &'static str {
        "asus-rog-speednova"
    }

    fn matches(&self, node: &HidrawNode) -> bool {
        node.is_usb()
            && node.vid == ASUS_VID
            && matches!(node.pid, PID_CETRA_OPEN | 0x1AFA | 0x1D41 | 0x1B84 | 0x1AD3)
            && node.descriptor.has_usage_page(0xFF00)
            && node.descriptor.has_report_id(REPORT_ID_ASUS)
    }

    fn query(&self, node: &HidrawNode, transport: &mut dyn HidTransport) -> Result<Device> {
        let (name, category) = Self::display_name_and_category(node);
        let id = DeviceId::wireless_24ghz(node.vid, node.pid);
        let connection = ConnectionKind::Wireless24Ghz {
            vid: node.vid,
            pid: node.pid,
            hidraw_path: Some(node.dev_path.to_string_lossy().to_string()),
        };

        let reading = if node.pid == PID_CETRA_OPEN {
            Self::query_cetra_open(transport)?
        } else {
            Self::query_standard_headset(transport)?
        };

        let (connected, battery, note) = match reading {
            AsusReading::Offline => (
                false,
                BatteryInfo::unavailable("Asleep / In case"),
                Some("2.4 GHz dongle active".to_string()),
            ),
            AsusReading::Single {
                percentage,
                charging,
            } => (
                true,
                BatteryInfo::Single {
                    percentage,
                    charging,
                },
                None,
            ),
            AsusReading::SplitEarbuds {
                left,
                right,
                case,
                charging,
            } => (
                true,
                BatteryInfo::SplitEarbuds {
                    left,
                    right,
                    case,
                    charging,
                },
                None,
            ),
        };

        Ok(Device {
            id,
            name,
            category,
            connection,
            connected,
            battery,
            supports_bluetooth_toggle: false,
            action_state: DeviceActionState::Idle,
            note,
        })
    }

    fn fallback_device(&self, node: &HidrawNode, reason: String) -> Device {
        let (name, category) = Self::display_name_and_category(node);
        Device {
            id: DeviceId::wireless_24ghz(node.vid, node.pid),
            name,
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
            note: Some("Install udev/99-periphery.rules for hidraw access".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_asus_ff_aa_as_offline_asleep() {
        let mut nak = [0u8; 64];
        nak[0] = 0xCC;
        nak[1] = 0xFF;
        nak[2] = 0xAA;
        nak[3] = 0x12;
        nak[4] = 0x12;
        assert_eq!(parse_cetra_open_battery(&nak), None);
    }

    #[test]
    fn parses_cetra_open_split_left_right_case_battery() {
        let mut resp = [0u8; 64];
        resp[0] = 0xCC;
        resp[1] = 0x12;
        resp[2] = 0x12;
        resp[5] = 95; // Left
        resp[6] = 90; // Right
        resp[7] = 80; // Case
        assert_eq!(
            parse_cetra_open_battery(&resp),
            Some((Some(95), Some(90), Some(80)))
        );

        // Absent case (0xFF > 100)
        resp[7] = 0xFF;
        assert_eq!(
            parse_cetra_open_battery(&resp),
            Some((Some(95), Some(90), None))
        );
    }

    #[test]
    fn parses_cetra_open_charging_flags() {
        let mut resp = [0u8; 64];
        resp[0] = 0xCC;
        resp[1] = 0x12;
        resp[2] = 0x11;
        resp[5] = 0x00;
        assert_eq!(
            parse_cetra_open_charging(&resp),
            Some(ChargingState::Discharging)
        );
        resp[5] = 0x03;
        assert_eq!(
            parse_cetra_open_charging(&resp),
            Some(ChargingState::Charging)
        );
    }
}
