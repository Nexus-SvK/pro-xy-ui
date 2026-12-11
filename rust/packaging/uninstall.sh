#!/usr/bin/env bash
# Removes what install.sh added. Keeps ~/.pro-xyrc.json, ~/pro-xy-logs and ~/.auto-respond.
set -euo pipefail
rm -rf "$HOME/.local/share/pro-xy-native"
rm -f "$HOME/.local/bin/pro-xy-native" "$HOME/.local/share/applications/pro-xy-native.desktop"
echo "Removed pro-xy-native. Your config, logs and auto responses are kept."
