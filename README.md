# Periphery

Native Linux desktop application written in **Rust + GPUI (Wayland)** to monitor battery levels of wireless peripherals across **Bluetooth** and **2.4 GHz USB dongles**, with quick **Connect / Disconnect** actions for Bluetooth devices and automatic **Omarchy** theme syncing.

## Features

- **Unified Bluetooth, 2.4 GHz & Wired USB view**: Active wireless and wired USB peripherals at the top, standby dongles and offline paired Bluetooth devices below, and recently unplugged wired USB history at the bottom of the full GPUI window (hidden in the top-bar popup to keep it compact).
- **Real-time Bluetooth (`BlueZ` + `UPower`)**: Instant updates via D-Bus signals (`PropertiesChanged`, `InterfacesAdded`/`Removed`), battery readouts, split **L / R / Case** telemetry for Xiaomi / Redmi / POCO earbuds over RFCOMM (`0000fd2d`), and one-click **Connect / Disconnect**.
- **Pure-Rust 2.4 GHz `hidraw` drivers**:
  - **MCHOSE A7 Pro (`5253:1021`)** & `0x5253` / `0x3837` M-HUB family (battery %, charging state, awake/standby detection).
  - **ASUS ROG Cetra Open Wireless (`0b05:1cac`)** & ROG SpeedNova headsets (split Left / Right / Case percentages + charging flags).
  - **8BitDo Ultimate 2 (`2dc8:6013`)** (`0xFFA0` vendor HID battery query) and clean receiver detection for **8BitDo Retro Keyboard (`2dc8:5201`)** & **Retro R8 Mouse (`2dc8:5206`)**.
  - Automatic fallback for any wireless peripheral supported by Linux kernel power supplies (`UPower` / `/sys/class/power_supply`).
- **Live Omarchy theme sync**: Reads `~/.local/state/omarchy/current/theme/colors.toml` (with legacy `~/.config/omarchy/current/` fallback) and hot-reloads on theme switches, with a dark fallback palette.
- **Native Omarchy top-bar plugin (`dani.periphery`)**: Always-on battery indicator in the top bar next to Bluetooth; left-click opens a native Omarchy popup card with all Bluetooth + 2.4 GHz devices and Connect/Disconnect actions, right-click opens the full GPUI window.
- **Keyboard-first controls**: `R` to refresh, `Esc` or `Q` to close.

## Install (Omarchy / Arch Linux)

```bash
./scripts/install.sh
```

Then install the `udev` rules once for non-root 2.4 GHz `hidraw` access:

```bash
sudo cp udev/99-periphery.rules /etc/udev/rules.d/99-periphery.rules
sudo udevadm control --reload-rules && sudo udevadm trigger
```

Optional Hyprland window rule (floating centered popup):

```ini
windowrule = float on, size 500 640, center on, match:class ^(periphery)$
```

## CLI & Diagnostics

```bash
periphery                        # Launch native GPUI window
periphery --list                 # Print all detected Bluetooth + 2.4 GHz devices and batteries
periphery --json                 # Emit machine-readable JSON snapshot (used by dani.periphery)
periphery --connect <PATH>       # Connect a Bluetooth device by BlueZ object path
periphery --disconnect <PATH>    # Disconnect a Bluetooth device by BlueZ object path
periphery --probe                # Inspect raw USB hidraw descriptors and matched 2.4 GHz drivers
```

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
