use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tokio::sync::mpsc;
use tracing::{debug, error, warn};

use crate::backend::bluez::BluezBackend;
use crate::backend::hid::HidBackend;
use crate::backend::upower::{UpowerBackend, read_sysfs_peripheral_batteries};
use crate::domain::{DeviceActionState, DeviceCommand, DeviceId, DeviceSnapshot, merge_sources};

const HID_POLL_INTERVAL: Duration = Duration::from_secs(30);

/// Events pushed from the background device service into the GPUI UI layer.
#[derive(Debug, Clone)]
pub enum ServiceEvent {
    Snapshot(DeviceSnapshot),
    ActionError {
        device_id: DeviceId,
        message: String,
    },
}

/// Collect a one-shot snapshot across BlueZ, UPower/sysfs, and 2.4 GHz `hidraw` backends.
pub async fn collect_snapshot_once() -> DeviceSnapshot {
    let hid_backend = Arc::new(HidBackend::new());
    let (bluez, upower) = match zbus::Connection::system().await {
        Ok(conn) => (
            Some(BluezBackend::new(conn.clone())),
            Some(UpowerBackend::new(conn)),
        ),
        Err(err) => {
            warn!("System D-Bus unavailable (Bluetooth/UPower disabled): {err:#}");
            (None, None)
        }
    };

    collect_with_backends(
        bluez.as_ref(),
        upower.as_ref(),
        &hid_backend,
        &HashMap::new(),
    )
    .await
}

async fn collect_with_backends(
    bluez: Option<&BluezBackend>,
    upower: Option<&UpowerBackend>,
    hid_backend: &Arc<HidBackend>,
    pending_actions: &HashMap<DeviceId, DeviceActionState>,
) -> DeviceSnapshot {
    let mut warnings = Vec::new();

    let bluez_devices = match bluez {
        Some(bz) => match bz.list_devices().await {
            Ok(list) => list,
            Err(err) => {
                warn!("BlueZ query failed: {err:#}");
                warnings.push(format!("Bluetooth unavailable: {err}"));
                Vec::new()
            }
        },
        None => {
            warnings.push("System D-Bus unavailable (Bluetooth disabled)".to_string());
            Vec::new()
        }
    };

    let upower_devices = match upower {
        Some(up) => match up.list_devices().await {
            Ok(list) => list,
            Err(err) => {
                debug!("UPower query failed, falling back to sysfs: {err:#}");
                read_sysfs_peripheral_batteries()
            }
        },
        None => read_sysfs_peripheral_batteries(),
    };

    let hid_ref = Arc::clone(hid_backend);
    let (hid_devices, hid_warnings) = tokio::task::spawn_blocking(move || hid_ref.scan_devices())
        .await
        .unwrap_or_else(|err| {
            error!("HID scan worker panicked: {err}");
            (Vec::new(), vec!["HID scanner task failed".to_string()])
        });
    warnings.extend(hid_warnings);

    let devices = merge_sources(bluez_devices, upower_devices, hid_devices, pending_actions);
    DeviceSnapshot {
        devices,
        warnings,
        last_updated: SystemTime::now(),
    }
}

/// Spawn the background Tokio runtime + device monitoring loop for the GPUI frontend.
pub fn spawn_background_service() -> (
    async_channel::Sender<DeviceCommand>,
    async_channel::Receiver<ServiceEvent>,
) {
    let (cmd_tx, cmd_rx) = async_channel::unbounded::<DeviceCommand>();
    let (evt_tx, evt_rx) = async_channel::unbounded::<ServiceEvent>();

    std::thread::Builder::new()
        .name("periphery-service".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    error!("Failed to create Tokio runtime: {err}");
                    return;
                }
            };

            runtime.block_on(service_loop(cmd_rx, evt_tx));
        })
        .expect("Failed to spawn background device service thread");

    (cmd_tx, evt_rx)
}

async fn service_loop(
    cmd_rx: async_channel::Receiver<DeviceCommand>,
    evt_tx: async_channel::Sender<ServiceEvent>,
) {
    let hid_backend = Arc::new(HidBackend::new());
    let (bluez, upower) = match zbus::Connection::system().await {
        Ok(conn) => (
            Some(BluezBackend::new(conn.clone())),
            Some(UpowerBackend::new(conn)),
        ),
        Err(err) => {
            warn!("System D-Bus unavailable: {err:#}");
            (None, None)
        }
    };

    let (bluez_change_tx, mut bluez_change_rx) = mpsc::channel::<()>(16);
    if let Some(ref bz) = bluez {
        bz.spawn_watcher(bluez_change_tx);
    }

    let (action_done_tx, mut action_done_rx) = mpsc::channel::<(DeviceId, Result<(), String>)>(16);
    let mut pending_actions: HashMap<DeviceId, DeviceActionState> = HashMap::new();

    // Initial full snapshot.
    let initial = collect_with_backends(
        bluez.as_ref(),
        upower.as_ref(),
        &hid_backend,
        &pending_actions,
    )
    .await;
    if evt_tx.send(ServiceEvent::Snapshot(initial)).await.is_err() {
        return;
    }

    let mut poll_interval = tokio::time::interval(HID_POLL_INTERVAL);
    poll_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // Consume the immediate first tick since we just collected the initial snapshot.
    poll_interval.tick().await;

    loop {
        tokio::select! {
            _ = poll_interval.tick() => {
                let snap = collect_with_backends(
                    bluez.as_ref(),
                    upower.as_ref(),
                    &hid_backend,
                    &pending_actions,
                ).await;
                if evt_tx.send(ServiceEvent::Snapshot(snap)).await.is_err() {
                    break;
                }
            }
            Some(()) = bluez_change_rx.recv() => {
                // Coalesce rapid bursts of BlueZ PropertiesChanged signals.
                tokio::time::sleep(Duration::from_millis(120)).await;
                while bluez_change_rx.try_recv().is_ok() {}
                let snap = collect_with_backends(
                    bluez.as_ref(),
                    upower.as_ref(),
                    &hid_backend,
                    &pending_actions,
                ).await;
                if evt_tx.send(ServiceEvent::Snapshot(snap)).await.is_err() {
                    break;
                }
            }
            Some((device_id, outcome)) = action_done_rx.recv() => {
                pending_actions.remove(&device_id);
                if let Err(message) = outcome {
                    let _ = evt_tx
                        .send(ServiceEvent::ActionError {
                            device_id,
                            message,
                        })
                        .await;
                }
                let snap = collect_with_backends(
                    bluez.as_ref(),
                    upower.as_ref(),
                    &hid_backend,
                    &pending_actions,
                ).await;
                if evt_tx.send(ServiceEvent::Snapshot(snap)).await.is_err() {
                    break;
                }
            }
            cmd_res = cmd_rx.recv() => {
                let Ok(cmd) = cmd_res else {
                    break;
                };
                match cmd {
                    DeviceCommand::RefreshAll => {
                        let snap = collect_with_backends(
                            bluez.as_ref(),
                            upower.as_ref(),
                            &hid_backend,
                            &pending_actions,
                        ).await;
                        if evt_tx.send(ServiceEvent::Snapshot(snap)).await.is_err() {
                            break;
                        }
                    }
                    DeviceCommand::ConnectBluetooth { id, object_path } => {
                        let Some(bz) = bluez.clone() else {
                            let _ = evt_tx.send(ServiceEvent::ActionError {
                                device_id: id,
                                message: "Bluetooth D-Bus service is unavailable".to_string(),
                            }).await;
                            continue;
                        };
                        pending_actions.insert(id.clone(), DeviceActionState::Connecting);
                        let snap = collect_with_backends(
                            bluez.as_ref(),
                            upower.as_ref(),
                            &hid_backend,
                            &pending_actions,
                        ).await;
                        let _ = evt_tx.send(ServiceEvent::Snapshot(snap)).await;

                        let tx = action_done_tx.clone();
                        tokio::spawn(async move {
                            let res = bz
                                .connect_device(&object_path)
                                .await
                                .map_err(|e| format!("{e:#}"));
                            let _ = tx.send((id, res)).await;
                        });
                    }
                    DeviceCommand::DisconnectBluetooth { id, object_path } => {
                        let Some(bz) = bluez.clone() else {
                            let _ = evt_tx.send(ServiceEvent::ActionError {
                                device_id: id,
                                message: "Bluetooth D-Bus service is unavailable".to_string(),
                            }).await;
                            continue;
                        };
                        pending_actions.insert(id.clone(), DeviceActionState::Disconnecting);
                        let snap = collect_with_backends(
                            bluez.as_ref(),
                            upower.as_ref(),
                            &hid_backend,
                            &pending_actions,
                        ).await;
                        let _ = evt_tx.send(ServiceEvent::Snapshot(snap)).await;

                        let tx = action_done_tx.clone();
                        tokio::spawn(async move {
                            let res = bz
                                .disconnect_device(&object_path)
                                .await
                                .map_err(|e| format!("{e:#}"));
                            let _ = tx.send((id, res)).await;
                        });
                    }
                }
            }
        }
    }
}
