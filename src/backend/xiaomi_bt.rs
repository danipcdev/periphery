use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd as StdOwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use tokio::sync::{Mutex, oneshot};
use tracing::{debug, warn};
use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};

use crate::domain::{BatteryInfo, ChargingState};

/// Xiaomi MIWEAR / MMA Bluetooth Classic RFCOMM service UUID.
pub const XIAOMI_MMA_UUID: &str = "0000fd2d-0000-1000-8000-00805f9b34fb";
const PROFILE_OBJECT_PATH: &str = "/dev/periphery/XiaomiMmaProfile";
const BLUEZ_SERVICE: &str = "org.bluez";
const PROFILE_MANAGER_PATH: &str = "/org/bluez";
const PROFILE_MANAGER_IFACE: &str = "org.bluez.ProfileManager1";
const DEVICE_IFACE: &str = "org.bluez.Device1";

/// Decoded single-cell battery telemetry from a Xiaomi RCSP byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XiaomiCellBattery {
    pub percentage: u8,
    pub charging: bool,
}

/// Decoded Left / Right / Case telemetry from Xiaomi `GET_TARGET_INFO` (opcode `0x02`, TLV `0x07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XiaomiSplitBattery {
    pub left: Option<XiaomiCellBattery>,
    pub right: Option<XiaomiCellBattery>,
    pub case: Option<XiaomiCellBattery>,
}

impl XiaomiSplitBattery {
    pub fn has_any(&self) -> bool {
        self.left.is_some() || self.right.is_some() || self.case.is_some()
    }

    pub fn to_battery_info(self) -> BatteryInfo {
        let any_charging = [self.left, self.right, self.case]
            .into_iter()
            .flatten()
            .any(|cell| cell.charging);
        let charging = if any_charging {
            ChargingState::Charging
        } else {
            ChargingState::Discharging
        };
        BatteryInfo::SplitEarbuds {
            left: self.left.map(|c| c.percentage),
            right: self.right.map(|c| c.percentage),
            case: self.case.map(|c| c.percentage),
            charging,
        }
    }
}

/// Build a read-only Xiaomi RCSP `GET_TARGET_INFO` (`0x02`) frame requesting all attributes.
pub fn build_get_target_info_frame(seq: u8) -> [u8; 13] {
    [
        0xFE, 0xDC, 0xBA, // Header
        0xC4, // Flags: command (0x80) | wants reply (0x40) | earphone app (0x04)
        0x02, // Opcode: GET_TARGET_INFO
        0x00, 0x05, // Payload length (BE): seq (1) + attribute mask (4)
        seq,  // Sequence number
        0xFF, 0xFF, 0xFF, 0xFF, // Attribute mask: all
        0xEF, // Trailer
    ]
}

/// Decode a single Xiaomi RCSP battery byte:
/// - `0xFF` => absent / unknown
/// - bit 7 (`0x80`) => charging flag
/// - bits 0..6 (`0x7F`) => percentage `0..=100`
pub fn decode_battery_byte(raw: u8) -> Option<XiaomiCellBattery> {
    if raw == 0xFF {
        return None;
    }
    let percentage = raw & 0x7F;
    if percentage > 100 {
        return None;
    }
    Some(XiaomiCellBattery {
        percentage,
        charging: (raw & 0x80) != 0,
    })
}

/// Parse a Xiaomi RCSP `GET_TARGET_INFO` (`0x02`) response stream and extract TLV `0x07`
/// (`[left, right, case]`).
pub fn parse_target_info_response(buf: &[u8]) -> Option<XiaomiSplitBattery> {
    let mut pos = 0;
    while pos + 8 <= buf.len() {
        // Locate FE DC BA header.
        if buf[pos] != 0xFE || buf[pos + 1] != 0xDC || buf[pos + 2] != 0xBA {
            pos += 1;
            continue;
        }
        let flags = buf[pos + 3];
        let opcode = buf[pos + 4];
        let payload_len = u16::from_be_bytes([buf[pos + 5], buf[pos + 6]]) as usize;
        let frame_total = 7 + payload_len + 1;
        if pos + frame_total > buf.len() {
            break;
        }
        if buf[pos + frame_total - 1] != 0xEF {
            pos += 1;
            continue;
        }

        // Response frames have bit 6 clear (e.g. 0x04) and carry [status, seq, tlvs...].
        let is_response = (flags & 0x40) == 0;
        if is_response && opcode == 0x02 && payload_len >= 2 {
            let payload = &buf[pos + 7..pos + 7 + payload_len];
            let status = payload[0];
            if status == 0x00 {
                let tlvs = &payload[2..];
                if let Some(split) = parse_battery_tlv(tlvs) {
                    return Some(split);
                }
            }
        }

        pos += frame_total;
    }
    None
}

fn parse_battery_tlv(tlvs: &[u8]) -> Option<XiaomiSplitBattery> {
    let mut i = 0;
    while i + 2 <= tlvs.len() {
        let len = tlvs[i] as usize;
        if len < 1 || i + 1 + len > tlvs.len() {
            break;
        }
        let tag = tlvs[i + 1];
        let value = &tlvs[i + 2..i + 1 + len];
        if tag == 0x07 && value.len() >= 3 {
            let split = XiaomiSplitBattery {
                left: decode_battery_byte(value[0]),
                right: decode_battery_byte(value[1]),
                case: decode_battery_byte(value[2]),
            };
            if split.has_any() {
                return Some(split);
            }
        }
        i += 1 + len;
    }
    None
}

type PendingMap = Arc<Mutex<HashMap<String, oneshot::Sender<StdOwnedFd>>>>;

struct XiaomiProfileHandler {
    pending: PendingMap,
}

#[zbus::interface(name = "org.bluez.Profile1")]
impl XiaomiProfileHandler {
    async fn release(&self) {
        debug!("BlueZ released Periphery Xiaomi MMA Profile1");
    }

    async fn new_connection(
        &self,
        device: OwnedObjectPath,
        fd: OwnedFd,
        _fd_properties: HashMap<String, OwnedValue>,
    ) {
        let std_fd: StdOwnedFd = fd.into();
        let mut guard = self.pending.lock().await;
        if let Some(tx) = guard.remove(device.as_str()) {
            let _ = tx.send(std_fd);
        } else {
            debug!(
                "Received unsolicited Xiaomi RFCOMM connection from {}; closing",
                device.as_str()
            );
        }
    }

    async fn request_disconnection(&self, device: OwnedObjectPath) {
        debug!(
            "BlueZ requested disconnection for Xiaomi profile on {}",
            device.as_str()
        );
    }
}

/// Native BlueZ `ProfileManager1` RFCOMM client for querying split L/R/Case batteries on
/// Xiaomi / Redmi / POCO earbuds exposing `0000fd2d-0000-1000-8000-00805f9b34fb`.
pub struct XiaomiBtClient {
    connection: Connection,
    pending: PendingMap,
    query_lock: Mutex<()>,
}

impl XiaomiBtClient {
    /// Register the client `org.bluez.Profile1` handler for `0000fd2d` on a dedicated system
    /// D-Bus connection.
    pub async fn connect_system() -> Result<Self> {
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let handler = XiaomiProfileHandler {
            pending: Arc::clone(&pending),
        };

        let connection = zbus::connection::Builder::system()?
            .serve_at(PROFILE_OBJECT_PATH, handler)?
            .build()
            .await
            .context("Failed to create D-Bus connection for Xiaomi Profile1")?;

        let pm = Proxy::new(
            &connection,
            BLUEZ_SERVICE,
            PROFILE_MANAGER_PATH,
            PROFILE_MANAGER_IFACE,
        )
        .await
        .context("Failed to build BlueZ ProfileManager1 proxy")?;

        let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
        opts.insert("Role", Value::from("client"));
        opts.insert("AutoConnect", Value::from(false));

        let profile_path = zbus::zvariant::ObjectPath::try_from(PROFILE_OBJECT_PATH)?;
        pm.call_method("RegisterProfile", &(profile_path, XIAOMI_MMA_UUID, opts))
            .await
            .context("BlueZ RegisterProfile for Xiaomi 0000fd2d failed")?;

        debug!("Registered BlueZ Profile1 for Xiaomi MMA ({XIAOMI_MMA_UUID})");

        Ok(Self {
            connection,
            pending,
            query_lock: Mutex::new(()),
        })
    }

    /// Connect briefly to the device's `0000fd2d` RFCOMM channel, send a single read-only
    /// `GET_TARGET_INFO` (`0x02`) query, parse `[left, right, case]`, and close the socket.
    pub async fn query_split_battery(
        &self,
        device_object_path: &str,
    ) -> Result<XiaomiSplitBattery> {
        let _guard = self.query_lock.lock().await;

        let (tx, rx) = oneshot::channel::<StdOwnedFd>();
        {
            let mut map = self.pending.lock().await;
            map.insert(device_object_path.to_string(), tx);
        }

        let device_proxy = Proxy::new(
            &self.connection,
            BLUEZ_SERVICE,
            device_object_path,
            DEVICE_IFACE,
        )
        .await
        .with_context(|| format!("Failed to build BlueZ Device1 proxy for {device_object_path}"))?;

        let connect_res = tokio::time::timeout(
            Duration::from_secs(4),
            device_proxy.call_method("ConnectProfile", &(XIAOMI_MMA_UUID,)),
        )
        .await;

        match connect_res {
            Ok(Ok(_)) => {}
            Ok(Err(err)) => {
                self.pending.lock().await.remove(device_object_path);
                return Err(err).with_context(|| {
                    format!(
                        "BlueZ ConnectProfile({XIAOMI_MMA_UUID}) failed for {device_object_path}"
                    )
                });
            }
            Err(_) => {
                self.pending.lock().await.remove(device_object_path);
                bail!("Timed out connecting to Xiaomi MMA profile on {device_object_path}");
            }
        }

        let fd = match tokio::time::timeout(Duration::from_secs(2), rx).await {
            Ok(Ok(fd)) => fd,
            _ => {
                self.pending.lock().await.remove(device_object_path);
                bail!("Did not receive RFCOMM fd from BlueZ for {device_object_path}");
            }
        };

        tokio::task::spawn_blocking(move || exchange_get_target_info(fd))
            .await
            .context("Xiaomi RFCOMM I/O worker panicked")?
    }

    /// Unregister the BlueZ profile cleanly when shutting down (best effort).
    pub async fn unregister(&self) {
        if let Ok(pm) = Proxy::new(
            &self.connection,
            BLUEZ_SERVICE,
            PROFILE_MANAGER_PATH,
            PROFILE_MANAGER_IFACE,
        )
        .await
            && let Ok(path) = zbus::zvariant::ObjectPath::try_from(PROFILE_OBJECT_PATH)
            && let Err(err) = pm.call_method("UnregisterProfile", &(path,)).await
        {
            warn!("Failed to unregister Xiaomi Profile1: {err}");
        }
    }
}

fn exchange_get_target_info(fd: StdOwnedFd) -> Result<XiaomiSplitBattery> {
    let mut file = std::fs::File::from(fd);

    // Give the earbuds' RFCOMM handler a brief moment to settle after link establishment
    // and drain any unsolicited greeting bytes before sending GET_TARGET_INFO.
    let mut accum = Vec::with_capacity(128);
    let mut chunk = [0u8; 256];
    let settle_deadline = Instant::now() + Duration::from_millis(250);
    while Instant::now() < settle_deadline {
        let rem = settle_deadline.saturating_duration_since(Instant::now());
        let millis = rem.as_millis().min(u16::MAX as u128) as u16;
        let mut fds = [PollFd::new(file.as_fd(), PollFlags::POLLIN)];
        if poll(&mut fds, PollTimeout::from(millis)).unwrap_or(0) > 0 {
            match file.read(&mut chunk) {
                Ok(n) if n > 0 => {
                    accum.extend_from_slice(&chunk[..n]);
                    if let Some(split) = parse_target_info_response(&accum) {
                        return Ok(split);
                    }
                }
                _ => break,
            }
        } else {
            break;
        }
    }

    for seq in 1u8..=2u8 {
        let req = build_get_target_info_frame(seq);
        file.write_all(&req)
            .context("Failed to write Xiaomi GET_TARGET_INFO frame")?;

        let deadline = Instant::now() + Duration::from_millis(800);
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let millis = remaining.as_millis().min(u16::MAX as u128) as u16;
            let mut fds = [PollFd::new(file.as_fd(), PollFlags::POLLIN)];
            let ready = poll(&mut fds, PollTimeout::from(millis))
                .context("poll failed on Xiaomi RFCOMM socket")?;
            if ready == 0 {
                break;
            }
            match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    accum.extend_from_slice(&chunk[..n]);
                    if let Some(split) = parse_target_info_response(&accum) {
                        return Ok(split);
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => continue,
                Err(err) => {
                    return Err(err).context("Failed reading Xiaomi RFCOMM response");
                }
            }
        }
    }

    bail!(
        "No valid Xiaomi battery TLV received ({} bytes read)",
        accum.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn builds_expected_get_target_info_frame() {
        assert_eq!(
            build_get_target_info_frame(1),
            [
                0xFE, 0xDC, 0xBA, 0xC4, 0x02, 0x00, 0x05, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xEF
            ]
        );
    }

    #[test]
    fn parses_real_xiaomi_openwear_stereo_pro_capture() {
        // Real captured 52-byte response from Xiaomi OpenWear Stereo Pro (24:B2:31:83:99:20)
        let raw = decode_hex(
            "fedcba0402002c00010501310531050503271750d702040102050003063105040750ff01020802020900020c00020d01020e03ef",
        );
        let split = parse_target_info_response(&raw).expect("valid Xiaomi target info");
        assert_eq!(
            split.left,
            Some(XiaomiCellBattery {
                percentage: 80,
                charging: false
            })
        );
        assert_eq!(split.right, None);
        assert_eq!(
            split.case,
            Some(XiaomiCellBattery {
                percentage: 1,
                charging: false
            })
        );
    }

    #[test]
    fn decodes_charging_bit_and_unknown_sentinel() {
        assert_eq!(decode_battery_byte(0xFF), None);
        assert_eq!(
            decode_battery_byte(0x80 | 65),
            Some(XiaomiCellBattery {
                percentage: 65,
                charging: true
            })
        );
        assert_eq!(
            decode_battery_byte(90),
            Some(XiaomiCellBattery {
                percentage: 90,
                charging: false
            })
        );
    }
}
