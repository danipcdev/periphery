#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
OMARCHY_PLUGINS_DIR="${HOME}/.config/omarchy/plugins"
PLUGIN_ID="dani.periphery"
PLUGIN_SRC="${REPO_ROOT}/omarchy-plugin/${PLUGIN_ID}"

echo "==> Building Periphery (release)..."
cargo build --release --manifest-path "${REPO_ROOT}/Cargo.toml"

mkdir -p "${BIN_DIR}" "${APP_DIR}"
install -m 0755 "${REPO_ROOT}/target/release/periphery" "${BIN_DIR}/periphery"
install -m 0644 "${REPO_ROOT}/assets/periphery.desktop" "${APP_DIR}/periphery.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${APP_DIR}" || true
fi

if [[ -d "${HOME}/.config/omarchy" ]]; then
    mkdir -p "${OMARCHY_PLUGINS_DIR}"
    rm -rf "${OMARCHY_PLUGINS_DIR}/${PLUGIN_ID}"
    cp -r "${PLUGIN_SRC}" "${OMARCHY_PLUGINS_DIR}/${PLUGIN_ID}"
    echo "    Plugin:  ${OMARCHY_PLUGINS_DIR}/${PLUGIN_ID}"
    if command -v omarchy >/dev/null 2>&1; then
        omarchy plugin validate "${OMARCHY_PLUGINS_DIR}/${PLUGIN_ID}"
        omarchy plugin enable "${PLUGIN_ID}" || true
        omarchy bar put "${PLUGIN_ID}" --before omarchy.bluetooth || true
    fi
fi

echo "==> Installed:"
echo "    Binary:  ${BIN_DIR}/periphery"
echo "    Desktop: ${APP_DIR}/periphery.desktop"
echo ""
echo "Optional (recommended once per machine for non-root 2.4 GHz hidraw access):"
echo "    sudo cp \"${REPO_ROOT}/udev/99-periphery.rules\" /etc/udev/rules.d/99-periphery.rules"
echo "    sudo udevadm control --reload-rules && sudo udevadm trigger"
