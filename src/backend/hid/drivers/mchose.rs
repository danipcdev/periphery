use std::thread;
use std::time::Duration;

use anyhow::{Result, bail};

use super::HidDeviceDriver;
use crate::backend::hid::transport::{HidTransport, HidrawNode};
use crate::domain::{
    BatteryInfo, ChargingState, ConnectionKind, Device, DeviceActionState, DeviceCategory, DeviceId,
};

const MCHOSE_VID_REALTEK: u16 = 0x5253;
const MCHOSE_VID_ALT: u16 = 0x3837;
const REPORT_SHORT: u8 = 0x11;
const REPORT_SHORT_LEN: usize = 21; // 1 byte report ID + 20 bytes payload
const CMD_IDENTITY: u8 = 0x06;

/// Driver for MCHOSE 2.4 GHz mice using the inverted M-HUB feature-report protocol (`0x11 0x06`),
/// including the MCHOSE A7 Pro (`5253:1021`) and L7/M7/A7/K7 series (`0x5253` / `0x3837`).
pub struct MchoseDriver;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MchoseIdentity {
    pub vid: u16,
    pub pid: u16,
    pub firmware: u32,
    pub connect_mode: u8,
    pub connected: bool,
    pub battery: u8,
    pub charging: bool,
}

impl MchoseDriver {
    fn display_name(node: &HidrawNode) -> String {
        match (node.vid, node.pid) {
            (0x5253, 0x1021) => "MCHOSE A7 Pro".to_string(),
            (0x5253, 0x1020) => "MCHOSE L7 / A7".to_string(),
            _ => node
                .name
                .strip_prefix("RealTek ")
                .unwrap_or(&node.name)
                .trim()
                .to_string(),
        }
    }

    pub fn query_identity(transport: &mut dyn HidTransport) -> Result<MchoseIdentity> {
        let mut req = [0xFFu8; REPORT_SHORT_LEN];
        req[0] = REPORT_SHORT;
        req[1] = CMD_IDENTITY ^ 0xFF;

        // First request after mouse sleep may return zeroed VID even though the frame is valid.
        for attempt in 0..4 {
            transport.set_feature(&req)?;
            if attempt > 0 {
                thread::sleep(Duration::from_millis(50));
            } else {
                thread::sleep(Duration::from_millis(40));
            }

            let resp = transport.get_feature(REPORT_SHORT, REPORT_SHORT_LEN)?;
            if let Some(identity) = parse_identity_response(&resp) {
                return Ok(identity);
            }

            thread::sleep(Duration::from_millis(120));
        }

        bail!("MCHOSE dongle returned empty identity after retries (mouse may be off or asleep)")
    }
}

/// Decode an inverted `0x11 0x06` feature response frame.
/// Returns `None` if the command echo does not match or the VID field is zero (idle/unready).
pub fn parse_identity_response(resp: &[u8]) -> Option<MchoseIdentity> {
    if resp.len() < 13 || resp[0] != REPORT_SHORT {
        return None;
    }
    let echoed_cmd = resp[1] ^ 0xFF;
    if echoed_cmd != CMD_IDENTITY {
        return None;
    }

    let mut data = [0u8; 20];
    let payload_len = (resp.len() - 2).min(data.len());
    for i in 0..payload_len {
        data[i] = resp[2 + i] ^ 0xFF;
    }

    let vid = u16::from_le_bytes([data[0], data[1]]);
    if vid == 0 {
        return None;
    }
    let pid = u16::from_le_bytes([data[2], data[3]]);
    let firmware = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let flags = data[8];
    let connect_mode = flags & 0b0000_0111;
    let connected = (flags & 0b0000_1000) != 0;
    let battery = data[9].min(100);
    let charging = data[10] != 0;

    Some(MchoseIdentity {
        vid,
        pid,
        firmware,
        connect_mode,
        connected,
        battery,
        charging,
    })
}

impl HidDeviceDriver for MchoseDriver {
    fn driver_name(&self) -> &'static str {
        "mchose-mhub"
    }

    fn matches(&self, node: &HidrawNode) -> bool {
        node.is_usb()
            && matches!(node.vid, MCHOSE_VID_REALTEK | MCHOSE_VID_ALT)
            && node.descriptor.has_usage_page(0xFF01)
            && node.descriptor.has_report_id(REPORT_SHORT)
    }

    fn query(&self, node: &HidrawNode, transport: &mut dyn HidTransport) -> Result<Device> {
        let name = Self::display_name(node);
        let id = DeviceId::wireless_24ghz(node.vid, node.pid);
        let connection = ConnectionKind::Wireless24Ghz {
            vid: node.vid,
            pid: node.pid,
            hidraw_path: Some(node.dev_path.to_string_lossy().to_string()),
        };

        match Self::query_identity(transport) {
            Ok(ident) => {
                let charging = if ident.charging {
                    ChargingState::Charging
                } else {
                    ChargingState::Discharging
                };
                let (connected, battery, note) = if ident.connected {
                    (
                        true,
                        BatteryInfo::Single {
                            percentage: ident.battery,
                            charging,
                        },
                        None,
                    )
                } else if ident.battery > 0 {
                    (
                        false,
                        BatteryInfo::Single {
                            percentage: ident.battery,
                            charging,
                        },
                        Some("Mouse in standby (last cached reading)".to_string()),
                    )
                } else {
                    (
                        false,
                        BatteryInfo::unavailable("Mouse asleep / standby"),
                        None,
                    )
                };

                Ok(Device {
                    id,
                    name,
                    category: DeviceCategory::Mouse,
                    connection,
                    connected,
                    battery,
                    supports_bluetooth_toggle: false,
                    action_state: DeviceActionState::Idle,
                    note,
                })
            }
            Err(_) => Ok(Device {
                id,
                name,
                category: DeviceCategory::Mouse,
                connection,
                connected: false,
                battery: BatteryInfo::unavailable("Mouse asleep / standby"),
                supports_bluetooth_toggle: false,
                action_state: DeviceActionState::Idle,
                note: Some("Dongle active; move mouse to wake".to_string()),
            }),
        }
    }

    fn fallback_device(&self, node: &HidrawNode, reason: String) -> Device {
        Device {
            id: DeviceId::wireless_24ghz(node.vid, node.pid),
            name: Self::display_name(node),
            category: DeviceCategory::Mouse,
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

    struct MockTransport {
        responses: Vec<Vec<u8>>,
        writes: Vec<Vec<u8>>,
    }

    impl HidTransport for MockTransport {
        fn set_feature(&mut self, report: &[u8]) -> Result<()> {
            self.writes.push(report.to_vec());
            Ok(())
        }
        fn get_feature(&mut self, _report_id: u8, _len: usize) -> Result<Vec<u8>> {
            Ok(self.responses.remove(0))
        }
        fn write_report(&mut self, _report: &[u8]) -> Result<()> {
            Ok(())
        }
        fn read_report(&mut self, _buf: &mut [u8], _timeout: Duration) -> Result<Option<usize>> {
            Ok(None)
        }
    }

    fn encode_mchose_response(cmd: u8, payload: &[u8]) -> Vec<u8> {
        let mut frame = vec![0xFFu8; REPORT_SHORT_LEN];
        frame[0] = REPORT_SHORT;
        frame[1] = cmd ^ 0xFF;
        for (i, &b) in payload.iter().enumerate() {
            frame[2 + i] = b ^ 0xFF;
        }
        frame
    }

    #[test]
    fn parses_real_mchose_a7_pro_97_percent_reply() {
        // Real captured payload from MCHOSE A7 Pro: 53 52 10 00 05 04 07 04 09 61 00 61
        let payload = [
            0x53, 0x52, 0x10, 0x00, 0x05, 0x04, 0x07, 0x04, 0x09, 0x61, 0x00, 0x61,
        ];
        let raw = encode_mchose_response(0x06, &payload);
        let parsed = parse_identity_response(&raw).expect("valid MCHOSE identity");
        assert_eq!(parsed.vid, 0x5253);
        assert_eq!(parsed.pid, 0x0010);
        assert_eq!(parsed.connect_mode, 1);
        assert!(parsed.connected);
        assert_eq!(parsed.battery, 97);
        assert!(!parsed.charging);
    }

    #[test]
    fn retries_when_first_identity_reply_is_zeroed() {
        let zeroed = encode_mchose_response(0x06, &[0u8; 12]);
        let valid = encode_mchose_response(
            0x06,
            &[
                0x53, 0x52, 0x10, 0x00, 0x05, 0x04, 0x07, 0x04, 0x09, 0x50, 0x01, 0x00,
            ],
        );
        let mut transport = MockTransport {
            responses: vec![zeroed, valid],
            writes: Vec::new(),
        };
        let ident = MchoseDriver::query_identity(&mut transport).expect("should succeed on retry");
        assert_eq!(transport.writes.len(), 2);
        assert_eq!(ident.battery, 80);
        assert!(ident.charging);
    }
}
