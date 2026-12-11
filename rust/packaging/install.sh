#!/usr/bin/env bash
# Installs pro-xy-native for the current user: no sudo, no Node, no internet.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DEST="$HOME/.local/share/pro-xy-native"
BIN="$HOME/.local/bin"
APPS="$HOME/.local/share/applications"
mkdir -p "$DEST" "$BIN" "$APPS"
install -m 755 "$HERE/pro-xy-native" "$DEST/pro-xy-native"
install -m 644 "$HERE/pro-xy-native.png" "$DEST/pro-xy-native.png"
ln -sf "$DEST/pro-xy-native" "$BIN/pro-xy-native"
cat > "$APPS/pro-xy-native.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=PRO-XY UI (Rust)
Comment=pro-xy and its window in one Rust binary
Exec=$DEST/pro-xy-native
Icon=$DEST/pro-xy-native.png
Terminal=false
Categories=Development;Network;
StartupWMClass=pro-xy-native
DESKTOP
echo "Installed. Start \"PRO-XY UI (Rust)\" from the app menu, or run: $BIN/pro-xy-native"
echo "Proxy only, no window: $BIN/pro-xy-native --headless"
echo "It uses ~/.pro-xyrc.json and ~/pro-xy-logs like pro-xy. Stop the Node pro-xy first: both want the same port."
