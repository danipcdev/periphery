#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"

echo "==> Building Periphery (release)..."
cargo build --release --manifest-path "${REPO_ROOT}/Cargo.toml"

mkdir -p "${BIN_DIR}" "${APP_DIR}"
install -m 0755 "${REPO_ROOT}/target/release/periphery" "${BIN_DIR}/periphery"
install -m 0644 "${REPO_ROOT}/assets/periphery.desktop" "${APP_DIR}/periphery.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${APP_DIR}" || true
fi

echo "==> Installed:"
echo "    Binary:  ${BIN_DIR}/periphery"
echo "    Desktop: ${APP_DIR}/periphery.desktop"
echo ""
echo "Optional (recommended for non-root 2.4 GHz hidraw access):"
echo "    sudo cp \"${REPO_ROOT}/udev/99-periphery.rules\" /etc/udev/rules.d/99-periphery.rules"
echo "    sudo udevadm control --reload-rules && sudo udevadm trigger"
