# Periphery

Native Linux desktop application built with **Rust** and **GPUI (Wayland)** to monitor battery levels of wireless peripherals across **Bluetooth** and **2.4 GHz USB dongles**, with quick **Connect / Disconnect** actions for Bluetooth devices and automatic **Omarchy** theme synchronization.

## Features

- Unified view of Bluetooth and 2.4 GHz wireless peripherals.
- Real-time Bluetooth status, battery reporting (`BlueZ` + `UPower`), and one-click Connect / Disconnect actions.
- Modular pure-Rust Linux `hidraw` drivers for 2.4 GHz wireless receivers (MCHOSE A7 Pro, ASUS ROG Cetra Open with split L/R/Case telemetry, 8BitDo receivers, and kernel-supported UPower peripherals).
- Live theme syncing with `~/.config/omarchy/current/theme/colors.toml` (with a dark fallback theme).
- Diagnostic CLI modes (`--list` and `--probe`) for headless checks and HID troubleshooting.

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- --list
cargo run
```
