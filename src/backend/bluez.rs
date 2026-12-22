use std::collections::HashMap;

use anyhow::{Context, Result};
use futures_lite::StreamExt;
use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::fdo::ObjectManagerProxy;
use zbus::names::BusName;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, MatchRule, MessageStream, Proxy};

use crate::backend::xiaomi_bt::XIAOMI_MMA_UUID;
use crate::domain::{
    BatteryInfo, ChargingState, ConnectionKind, Device, DeviceActionState, DeviceCategory,
    DeviceId, normalize_mac,
};

const BLUEZ_SERVICE: &str = "org.bluez";
const DEVICE_IFACE: &str = "org.bluez.Device1";
const BATTERY_IFACE: &str = "org.bluez.Battery1";

/// Result of a BlueZ scan including connected devices that advertise Xiaomi's `0000fd2d` service.
#[derive(Debug, Default)]
pub struct BluezScanResult {
    pub devices: Vec<Device>,
    pub xiaomi_mma_targets: Vec<(DeviceId, String)>,
}

/// BlueZ D-Bus backend for Bluetooth peripheral discovery, battery reading, and connect/disconnect.
#[derive(Clone)]
pub struct BluezBackend {
    connection: Connection,
}

impl BluezBackend {
    pub fn new(connection: Connection) -> Self {
        Self { connection }
    }

    pub async fn connect_system() -> Result<Self> {
        let connection = Connection::system()
            .await
            .context("Failed to connect to system D-Bus for BlueZ")?;
        Ok(Self::new(connection))
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// Enumerate paired or currently connected Bluetooth devices along with their Battery1 level.
    pub async fn list_devices(&self) -> Result<Vec<Device>> {
        Ok(self.scan_devices().await?.devices)
    }

    /// Enumerate Bluetooth devices and identify connected Xiaomi MMA (`0000fd2d`) peripherals.
    pub async fn scan_devices(&self) -> Result<BluezScanResult> {
        let proxy = ObjectManagerProxy::builder(&self.connection)
            .destination(BLUEZ_SERVICE)?
            .path("/")?
            .build()
            .await
            .context("Failed to create BlueZ ObjectManager proxy")?;

        let objects = proxy
            .get_managed_objects()
            .await
            .context("Failed to query BlueZ managed objects")?;

        let mut result = BluezScanResult::default();
        for (path, interfaces) in objects {
            if let Some((device, supports_xiaomi_mma)) = parse_bluez_object(&path, &interfaces) {
                if device.connected && supports_xiaomi_mma {
                    result
                        .xiaomi_mma_targets
                        .push((device.id.clone(), path.as_str().to_string()));
                }
                result.devices.push(device);
            }
        }
        Ok(result)
    }

    pub async fn connect_device(&self, object_path: &str) -> Result<()> {
        let proxy = Proxy::new(&self.connection, BLUEZ_SERVICE, object_path, DEVICE_IFACE)
            .await
            .with_context(|| format!("Failed to build BlueZ proxy for {object_path}"))?;
        proxy
            .call_method("Connect", &())
            .await
            .with_context(|| format!("Bluetooth Connect failed for {object_path}"))?;
        Ok(())
    }

    pub async fn disconnect_device(&self, object_path: &str) -> Result<()> {
        let proxy = Proxy::new(&self.connection, BLUEZ_SERVICE, object_path, DEVICE_IFACE)
            .await
            .with_context(|| format!("Failed to build BlueZ proxy for {object_path}"))?;
        proxy
            .call_method("Disconnect", &())
            .await
            .with_context(|| format!("Bluetooth Disconnect failed for {object_path}"))?;
        Ok(())
    }

    /// Spawn a background listener that notifies `notify_tx` whenever BlueZ emits property or
    /// interface changes.
    pub fn spawn_watcher(&self, notify_tx: mpsc::Sender<()>) {
        let connection = self.connection.clone();
        tokio::spawn(async move {
            let sender = match BusName::try_from(BLUEZ_SERVICE) {
                Ok(name) => name,
                Err(err) => {
                    warn!("Invalid BlueZ bus name: {err}");
                    return;
                }
            };
            let rule = match MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(sender)
            {
                Ok(builder) => builder.build(),
                Err(err) => {
                    warn!("Failed to build BlueZ D-Bus match rule: {err}");
                    return;
                }
            };

            let mut stream = match MessageStream::for_match_rule(rule, &connection, Some(64)).await
            {
                Ok(stream) => stream,
                Err(err) => {
                    warn!("Failed to subscribe to BlueZ D-Bus signals: {err}");
                    return;
                }
            };

            debug!("Subscribed to BlueZ D-Bus signals");
            while let Some(msg_res) = stream.next().await {
                if let Ok(msg) = msg_res {
                    let header = msg.header();
                    let member = header.member().map(|m| m.as_str());
                    if matches!(
                        member,
                        Some("PropertiesChanged" | "InterfacesAdded" | "InterfacesRemoved")
                    ) && notify_tx.try_send(()).is_err()
                    {
                        // Channel already has a pending notification or receiver dropped.
                        if notify_tx.is_closed() {
                            break;
                        }
                    }
                }
            }
        });
    }
}

type InterfaceMap = HashMap<zbus::names::OwnedInterfaceName, HashMap<String, OwnedValue>>;

fn parse_bluez_object(path: &OwnedObjectPath, interfaces: &InterfaceMap) -> Option<(Device, bool)> {
    let device_props = interfaces
        .iter()
        .find(|(iface, _)| iface.as_str() == DEVICE_IFACE)
        .map(|(_, props)| props)?;

    let paired = prop_bool(device_props, "Paired").unwrap_or(false);
    let connected = prop_bool(device_props, "Connected").unwrap_or(false);
    if !paired && !connected {
        return None;
    }

    let address = prop_string(device_props, "Address")?;
    let normalized_mac = normalize_mac(&address);
    let name = prop_string(device_props, "Alias")
        .or_else(|| prop_string(device_props, "Name"))
        .unwrap_or_else(|| normalized_mac.clone());
    let icon = prop_string(device_props, "Icon");
    let category = DeviceCategory::from_bluez_icon(icon.as_deref(), &name);

    let battery_pct = interfaces
        .iter()
        .find(|(iface, _)| iface.as_str() == BATTERY_IFACE)
        .and_then(|(_, props)| prop_u8(props, "Percentage"));

    let battery = match (connected, battery_pct) {
        (true, Some(percentage)) => BatteryInfo::Single {
            percentage: percentage.min(100),
            charging: ChargingState::Unknown,
        },
        (true, None) => BatteryInfo::unavailable("No battery reported"),
        (false, Some(percentage)) => BatteryInfo::Single {
            percentage: percentage.min(100),
            charging: ChargingState::Unknown,
        },
        (false, None) => BatteryInfo::unavailable("Disconnected"),
    };

    let supports_xiaomi_mma = prop_string_list(device_props, "UUIDs")
        .iter()
        .any(|u| u.eq_ignore_ascii_case(XIAOMI_MMA_UUID));

    Some((
        Device {
            id: DeviceId::bluetooth(&normalized_mac),
            name,
            category,
            connection: ConnectionKind::Bluetooth {
                address: normalized_mac,
                object_path: path.as_str().to_string(),
            },
            connected,
            battery,
            supports_bluetooth_toggle: true,
            action_state: DeviceActionState::Idle,
            note: None,
        },
        supports_xiaomi_mma,
    ))
}

fn prop_string_list(props: &HashMap<String, OwnedValue>, key: &str) -> Vec<String> {
    let Some(val) = props.get(key) else {
        return Vec::new();
    };
    Vec::<String>::try_from(val.clone()).unwrap_or_default()
}

fn prop_string(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let val = props.get(key)?;
    <&str>::try_from(val).ok().map(ToString::to_string)
}

fn prop_bool(props: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    let val = props.get(key)?;
    bool::try_from(val).ok()
}

fn prop_u8(props: &HashMap<String, OwnedValue>, key: &str) -> Option<u8> {
    let val = props.get(key)?;
    u8::try_from(val).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::names::InterfaceName;
    use zbus::zvariant::Value;

    #[test]
    fn parses_paired_bluez_device_with_battery() {
        let mut dev_props = HashMap::new();
        dev_props.insert(
            "Address".to_string(),
            OwnedValue::try_from(Value::from("24:b2:31:83:99:20")).unwrap(),
        );
        dev_props.insert(
            "Alias".to_string(),
            OwnedValue::try_from(Value::from("Xiaomi OpenWear Stereo Pro")).unwrap(),
        );
        dev_props.insert(
            "Icon".to_string(),
            OwnedValue::try_from(Value::from("audio-headset")).unwrap(),
        );
        dev_props.insert(
            "Paired".to_string(),
            OwnedValue::try_from(Value::from(true)).unwrap(),
        );
        dev_props.insert(
            "Connected".to_string(),
            OwnedValue::try_from(Value::from(true)).unwrap(),
        );

        let mut bat_props = HashMap::new();
        bat_props.insert(
            "Percentage".to_string(),
            OwnedValue::try_from(Value::from(40u8)).unwrap(),
        );

        let mut ifaces: InterfaceMap = HashMap::new();
        ifaces.insert(
            InterfaceName::try_from(DEVICE_IFACE).unwrap().into(),
            dev_props,
        );
        ifaces.insert(
            InterfaceName::try_from(BATTERY_IFACE).unwrap().into(),
            bat_props,
        );

        let path = OwnedObjectPath::try_from("/org/bluez/hci0/dev_24_B2_31_83_99_20").unwrap();
        let (dev, _xiaomi) = parse_bluez_object(&path, &ifaces).expect("device should parse");

        assert_eq!(dev.name, "Xiaomi OpenWear Stereo Pro");
        assert_eq!(dev.category, DeviceCategory::Earbuds);
        assert!(dev.connected);
        assert_eq!(dev.battery.primary_percentage(), Some(40));
        assert!(dev.supports_bluetooth_toggle);
    }

    #[test]
    fn ignores_unpaired_disconnected_bluez_devices() {
        let mut dev_props = HashMap::new();
        dev_props.insert(
            "Address".to_string(),
            OwnedValue::try_from(Value::from("AA:BB:CC:DD:EE:FF")).unwrap(),
        );
        dev_props.insert(
            "Paired".to_string(),
            OwnedValue::try_from(Value::from(false)).unwrap(),
        );
        dev_props.insert(
            "Connected".to_string(),
            OwnedValue::try_from(Value::from(false)).unwrap(),
        );

        let mut ifaces: InterfaceMap = HashMap::new();
        ifaces.insert(
            InterfaceName::try_from(DEVICE_IFACE).unwrap().into(),
            dev_props,
        );

        let path = OwnedObjectPath::try_from("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF").unwrap();
        assert!(parse_bluez_object(&path, &ifaces).is_none());
    }
}
