use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::mpsc;
use tracing::{debug, error, warn};

use crate::backend::bluez::BluezBackend;
use crate::backend::hid::HidBackend;
use crate::backend::upower::{UpowerBackend, read_sysfs_peripheral_batteries};
use crate::backend::wired_usb::WiredUsbBackend;
use crate::backend::xiaomi_bt::{XiaomiBtClient, XiaomiSplitBattery};
use crate::domain::{DeviceActionState, DeviceCommand, DeviceId, DeviceSnapshot, merge_sources};

const HID_POLL_INTERVAL: Duration = Duration::from_secs(30);
const XIAOMI_POLL_COOLDOWN: Duration = Duration::from_secs(20);

/// Events pushed from the background device service into the GPUI UI layer.
#[derive(Debug, Clone)]
pub enum ServiceEvent {
    Snapshot(DeviceSnapshot),
    ActionError {
        device_id: DeviceId,
        message: String,
    },
}

type XiaomiCache = HashMap<DeviceId, (Instant, XiaomiSplitBattery)>;

/// Collect a one-shot snapshot across BlueZ, Xiaomi RFCOMM, UPower/sysfs, 2.4 GHz `hidraw`,
/// and wired USB peripherals.
pub async fn collect_snapshot_once() -> DeviceSnapshot {
    let hid_backend = Arc::new(HidBackend::new());
    let wired_backend = Arc::new(WiredUsbBackend::new());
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

    let xiaomi = if bluez.is_some() {
        match XiaomiBtClient::connect_system().await {
            Ok(client) => Some(client),
            Err(err) => {
                debug!("Xiaomi MMA profile registration unavailable: {err:#}");
                None
            }
        }
    } else {
        None
    };

    let mut cache = XiaomiCache::new();
    let snapshot = collect_with_backends(
        bluez.as_ref(),
        upower.as_ref(),
        xiaomi.as_ref(),
        &mut cache,
        true,
        &hid_backend,
        &wired_backend,
        &HashMap::new(),
    )
    .await;

    if let Some(client) = xiaomi {
        client.unregister().await;
    }

    snapshot
}

#[allow(clippy::too_many_arguments)]
async fn collect_with_backends(
    bluez: Option<&BluezBackend>,
    upower: Option<&UpowerBackend>,
    xiaomi: Option<&XiaomiBtClient>,
    xiaomi_cache: &mut XiaomiCache,
    force_xiaomi_poll: bool,
    hid_backend: &Arc<HidBackend>,
    wired_backend: &Arc<WiredUsbBackend>,
    pending_actions: &HashMap<DeviceId, DeviceActionState>,
) -> DeviceSnapshot {
    let mut warnings = Vec::new();

    let (mut bluez_devices, xiaomi_targets) = match bluez {
        Some(bz) => match bz.scan_devices().await {
            Ok(scan) => (scan.devices, scan.xiaomi_mma_targets),
            Err(err) => {
                warn!("BlueZ query failed: {err:#}");
                warnings.push(format!("Bluetooth unavailable: {err}"));
                (Vec::new(), Vec::new())
            }
        },
        None => {
            warnings.push("System D-Bus unavailable (Bluetooth disabled)".to_string());
            (Vec::new(), Vec::new())
        }
    };

    // Evict cached Xiaomi split telemetry for devices that are no longer connected.
    let active_xiaomi_ids: HashSet<DeviceId> =
        xiaomi_targets.iter().map(|(id, _)| id.clone()).collect();
    xiaomi_cache.retain(|id, _| active_xiaomi_ids.contains(id));

    // Enrich connected Xiaomi 0xFD2D earbuds with split Left / Right / Case telemetry.
    if let Some(client) = xiaomi {
        let now = Instant::now();
        for (id, object_path) in &xiaomi_targets {
            let needs_query = force_xiaomi_poll
                || xiaomi_cache
                    .get(id)
                    .is_none_or(|(ts, _)| now.duration_since(*ts) >= XIAOMI_POLL_COOLDOWN);

            if needs_query {
                match client.query_split_battery(object_path).await {
                    Ok(split) => {
                        xiaomi_cache.insert(id.clone(), (Instant::now(), split));
                    }
                    Err(err) => {
                        debug!("Xiaomi RFCOMM battery query skipped for {object_path}: {err:#}");
                    }
                }
            }
        }
    }

    for dev in &mut bluez_devices {
        if let Some((_, split)) = xiaomi_cache.get(&dev.id) {
            dev.battery = split.to_battery_info();
        }
    }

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

    // Exclude any USB VID:PID already managed as a 2.4 GHz wireless dongle.
    let wireless_vid_pids: HashSet<(u16, u16)> = hid_devices
        .iter()
        .filter_map(|d| d.connection.usb_vid_pid())
        .collect();
    let wired_ref = Arc::clone(wired_backend);
    let wired_devices =
        tokio::task::spawn_blocking(move || wired_ref.scan_devices(&wireless_vid_pids))
            .await
            .unwrap_or_else(|err| {
                error!("Wired USB scan worker panicked: {err}");
                Vec::new()
            });

    let devices = merge_sources(
        bluez_devices,
        upower_devices,
        hid_devices,
        wired_devices,
        pending_actions,
    );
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
    let wired_backend = Arc::new(WiredUsbBackend::new());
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

    let xiaomi = if bluez.is_some() {
        match XiaomiBtClient::connect_system().await {
            Ok(client) => Some(client),
            Err(err) => {
                debug!("Xiaomi MMA profile unavailable: {err:#}");
                None
            }
        }
    } else {
        None
    };

    let (bluez_change_tx, mut bluez_change_rx) = mpsc::channel::<()>(16);
    if let Some(ref bz) = bluez {
        bz.spawn_watcher(bluez_change_tx);
    }

    let (action_done_tx, mut action_done_rx) = mpsc::channel::<(DeviceId, Result<(), String>)>(16);
    let mut pending_actions: HashMap<DeviceId, DeviceActionState> = HashMap::new();
    let mut xiaomi_cache = XiaomiCache::new();

    // Initial full snapshot.
    let initial = collect_with_backends(
        bluez.as_ref(),
        upower.as_ref(),
        xiaomi.as_ref(),
        &mut xiaomi_cache,
        true,
        &hid_backend,
        &wired_backend,
        &pending_actions,
    )
    .await;
    if evt_tx.send(ServiceEvent::Snapshot(initial)).await.is_err() {
        if let Some(client) = xiaomi {
            client.unregister().await;
        }
        return;
    }

    let mut poll_interval = tokio::time::interval(HID_POLL_INTERVAL);
    poll_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    poll_interval.tick().await;

    loop {
        tokio::select! {
            _ = poll_interval.tick() => {
                let snap = collect_with_backends(
                    bluez.as_ref(),
                    upower.as_ref(),
                    xiaomi.as_ref(),
                    &mut xiaomi_cache,
                    true,
                    &hid_backend,
                    &wired_backend,
                    &pending_actions,
                ).await;
                if evt_tx.send(ServiceEvent::Snapshot(snap)).await.is_err() {
                    break;
                }
            }
            Some(()) = bluez_change_rx.recv() => {
                tokio::time::sleep(Duration::from_millis(150)).await;
                while bluez_change_rx.try_recv().is_ok() {}
                let snap = collect_with_backends(
                    bluez.as_ref(),
                    upower.as_ref(),
                    xiaomi.as_ref(),
                    &mut xiaomi_cache,
                    false,
                    &hid_backend,
                    &wired_backend,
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
                    xiaomi.as_ref(),
                    &mut xiaomi_cache,
                    true,
                    &hid_backend,
                    &wired_backend,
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
                            xiaomi.as_ref(),
                            &mut xiaomi_cache,
                            true,
                            &hid_backend,
                            &wired_backend,
                            &pending_actions,
                        ).await;
                        if evt_tx.send(ServiceEvent::Snapshot(snap)).await.is_err() {
                            break;
                        }
                    }
                    DeviceCommand::ForgetWired { id } => {
                        let wired_ref = Arc::clone(&wired_backend);
                        let _ = tokio::task::spawn_blocking(move || wired_ref.forget(&id)).await;
                        let snap = collect_with_backends(
                            bluez.as_ref(),
                            upower.as_ref(),
                            xiaomi.as_ref(),
                            &mut xiaomi_cache,
                            false,
                            &hid_backend,
                            &wired_backend,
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
                            xiaomi.as_ref(),
                            &mut xiaomi_cache,
                            false,
                            &hid_backend,
                            &wired_backend,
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
                            xiaomi.as_ref(),
                            &mut xiaomi_cache,
                            false,
                            &hid_backend,
                            &wired_backend,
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

    if let Some(client) = xiaomi {
        client.unregister().await;
    }
}
