pub mod asus_rog;
pub mod eightbitdo;
pub mod mchose;

use anyhow::Result;

use super::transport::{HidTransport, HidrawNode};
use crate::domain::Device;

/// Pluggable 2.4 GHz HID peripheral battery driver.
pub trait HidDeviceDriver: Send + Sync {
    /// Short driver name for logs and `--probe` output.
    fn driver_name(&self) -> &'static str;

    /// Returns true if this driver handles the given Linux `hidraw` interface.
    fn matches(&self, node: &HidrawNode) -> bool;

    /// Whether this driver needs read/write access to `/dev/hidrawN`.
    fn requires_io(&self) -> bool {
        true
    }

    /// Query battery/link telemetry using the provided HID transport.
    fn query(&self, node: &HidrawNode, transport: &mut dyn HidTransport) -> Result<Device>;

    /// Build a graceful fallback entry when opening `/dev/hidrawN` fails (e.g. missing udev rule).
    fn fallback_device(&self, node: &HidrawNode, reason: String) -> Device;
}

/// Default set of built-in 2.4 GHz drivers.
pub fn builtin_drivers() -> Vec<Box<dyn HidDeviceDriver>> {
    vec![
        Box::new(mchose::MchoseDriver),
        Box::new(asus_rog::AsusRogDriver),
        Box::new(eightbitdo::EightBitDoUltimateDriver),
        Box::new(eightbitdo::EightBitDoRetroReceiverDriver),
    ]
}
