#!/usr/bin/env bash
# Builds dist/pro-xy-native-<version>-linux-x64.tgz from a release binary.
# Build the binary on Ubuntu 22.04 (or in a container) so it runs there too.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BINARY="${1:?usage: build-package.sh <path to pro-xy-native release binary>}"
VERSION="$(grep -m1 '^version' "$HERE/../Cargo.toml" | cut -d'"' -f2)"
NAME="pro-xy-native-$VERSION"
WORK="$(mktemp -d)"
mkdir -p "$WORK/$NAME" "$HERE/../dist"
install -m 755 "$BINARY" "$WORK/$NAME/pro-xy-native"
cp "$HERE/install.sh" "$HERE/uninstall.sh" "$HERE/README.txt" "$HERE/pro-xy-native.png" "$WORK/$NAME/"
tar -czf "$HERE/../dist/$NAME-linux-x64.tgz" -C "$WORK" "$NAME"
rm -rf "$WORK"
echo "$HERE/../dist/$NAME-linux-x64.tgz"
