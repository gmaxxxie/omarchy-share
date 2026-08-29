#!/bin/bash
# omarchy:summary=Install Omarchy Share (LAN keyboard/mouse sharing)
# omarchy:requires-sudo=false
#
# Follows the Omarchy service-install conventions (see
# omarchy-install-service-* in /usr/share/omarchy/bin): install the engine
# package, copy binaries to ~/.local/bin, enable the user systemd unit,
# and (optionally) open LAN-scoped firewall rules.
set -euo pipefail

BIN_DIR="$HOME/.local/bin"
UNIT_NAME="omarchy-share.service"
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(dirname "$SCRIPT_DIR")"

echo "== Omarchy Share installer =="

# 1. Deskflow engine (official Arch package).
if command -v deskflow-core >/dev/null 2>&1; then
  echo "✓ deskflow already installed"
else
  echo "Installing deskflow (official extra package)..."
  if command -v sudo >/dev/null 2>&1; then
    sudo pacman -S --needed deskflow
  else
    echo "⚠ sudo unavailable — install deskflow manually:  sudo pacman -S deskflow"
  fi
fi

# 2. Build release binaries.
echo "Building release binaries (cargo build --release)..."
cargo build --release --manifest-path "$ROOT_DIR/Cargo.toml"

mkdir -p "$BIN_DIR"
install -m 0755 "$ROOT_DIR/target/release/omarchy-share"  "$BIN_DIR/omarchy-share"
install -m 0755 "$ROOT_DIR/target/release/omarchy-shared" "$BIN_DIR/omarchy-shared"
echo "✓ installed to $BIN_DIR"

# 3. User systemd unit (graphical-session.target — Omarchy convention).
mkdir -p "$HOME/.config/systemd/user"
install -m 0644 "$SCRIPT_DIR/omarchy-share.service" "$HOME/.config/systemd/user/$UNIT_NAME"
systemctl --user daemon-reload
systemctl --user enable --now "$UNIT_NAME" 2>/dev/null || true
echo "✓ systemd user unit enabled"

# 4. Firewall (optional, interactive).
if command -v ufw >/dev/null 2>&1 && (systemctl is-active --quiet ufw 2>/dev/null || ufw status | grep -q 'Status: active' 2>/dev/null); then
  echo
  read -r -p "Open LAN-scoped firewall rules for Omarchy Share? [y/N] " ans
  if [[ "$ans" =~ ^[Yy]$ ]]; then
    "$BIN_DIR/omarchy-share" firewall allow-lan --apply || echo "⚠ firewall rules not applied"
  fi
fi

echo
echo "✅ Omarchy Share installed."
echo "   Next:  omarchy-share set-role server   (on the machine with the keyboard)"
echo "          omarchy-share set-role client   (on the machine you want to control)"
echo "   Diagnose:  omarchy-share doctor"