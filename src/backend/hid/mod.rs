pub mod descriptor;
pub mod drivers;
pub mod transport;

use std::fmt::Write as _;

use tracing::{debug, warn};

pub use descriptor::HidDescriptorInfo;
pub use drivers::{HidDeviceDriver, builtin_drivers};
pub use transport::{HidTransport, HidrawNode, LinuxHidraw, enumerate_hidraw_nodes};

use crate::domain::Device;

/// Coordinates 2.4 GHz HID peripheral discovery and telemetry querying across built-in drivers.
pub struct HidBackend {
    drivers: Vec<Box<dyn HidDeviceDriver>>,
}

impl Default for HidBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl HidBackend {
    pub fn new() -> Self {
        Self {
            drivers: builtin_drivers(),
        }
    }

    /// Scan `/sys/class/hidraw` and query every matched 2.4 GHz peripheral.
    /// Returns `(devices, warnings)`.
    pub fn scan_devices(&self) -> (Vec<Device>, Vec<String>) {
        let nodes = enumerate_hidraw_nodes();
        let mut devices = Vec::new();
        let mut warnings = Vec::new();

        for node in &nodes {
            let Some(driver) = self.drivers.iter().find(|d| d.matches(node)) else {
                continue;
            };

            debug!(
                driver = driver.driver_name(),
                path = %node.dev_path.display(),
                vid = format!("{:04x}", node.vid),
                pid = format!("{:04x}", node.pid),
                "Matched 2.4 GHz HID node"
            );

            if !driver.requires_io() {
                devices
                    .push(driver.fallback_device(node, "No 2.4 GHz battery telemetry".to_string()));
                continue;
            }

            match LinuxHidraw::open(&node.dev_path) {
                Ok(mut transport) => {
                    transport.drain_pending();
                    match driver.query(node, &mut transport) {
                        Ok(device) => devices.push(device),
                        Err(err) => {
                            warn!(
                                driver = driver.driver_name(),
                                path = %node.dev_path.display(),
                                "HID query failed: {err:#}"
                            );
                            devices.push(driver.fallback_device(node, format!("HID error: {err}")));
                        }
                    }
                }
                Err(err) => {
                    let msg = format!(
                        "Cannot open {} ({:04x}:{:04x}): permission denied or busy — install udev/99-periphery.rules",
                        node.dev_path.display(),
                        node.vid,
                        node.pid
                    );
                    warn!("{msg} ({err:#})");
                    warnings.push(msg);
                    devices.push(driver.fallback_device(node, "Permission denied".to_string()));
                }
            }
        }

        (devices, warnings)
    }

    /// Generate a diagnostic report of all USB `hidraw` nodes and matched driver results.
    pub fn probe_report(&self) -> String {
        let nodes = enumerate_hidraw_nodes();
        let mut out = String::new();
        let _ = writeln!(out, "=== Periphery HID Probe ({} nodes) ===", nodes.len());

        for node in &nodes {
            if !node.is_usb() {
                continue;
            }
            let pages: Vec<String> = node
                .descriptor
                .usage_pages
                .iter()
                .map(|p| format!("0x{p:04X}"))
                .collect();
            let rids: Vec<String> = node
                .descriptor
                .report_ids
                .iter()
                .map(|r| format!("0x{r:02X}"))
                .collect();

            let matched = self.drivers.iter().find(|d| d.matches(node));
            let driver_label = matched.map(|d| d.driver_name()).unwrap_or("-");

            let _ = writeln!(
                out,
                "{:<14} {:04x}:{:04x}  driver={:<22} pages=[{}] rids=[{}]  name=\"{}\"",
                node.dev_path.display(),
                node.vid,
                node.pid,
                driver_label,
                pages.join(", "),
                rids.join(", "),
                node.name
            );
        }

        let (devices, warnings) = self.scan_devices();
        let _ = writeln!(out, "\n=== Matched 2.4 GHz Devices ({}) ===", devices.len());
        for dev in devices {
            let status = if dev.connected {
                "connected"
            } else {
                "standby"
            };
            let _ = writeln!(
                out,
                "- {} [{}] ({}) -> {}{}",
                dev.name,
                dev.connection.short_label(),
                status,
                dev.battery.format_summary(),
                dev.note
                    .as_deref()
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default()
            );
        }
        if !warnings.is_empty() {
            let _ = writeln!(out, "\n=== Warnings ===");
            for w in warnings {
                let _ = writeln!(out, "! {w}");
            }
        }

        out
    }
}
