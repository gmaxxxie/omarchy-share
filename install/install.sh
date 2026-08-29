#!/bin/bash
# omarchy:summary=Install Omarchy Share (LAN keyboard/mouse sharing)
# omarchy:requires-sudo=false
#
# Follows Omarchy service-install conventions (see omarchy-install-service-*):
# install the engine package, copy binaries to ~/.local/bin, enable the user
# systemd unit, install the portal backend + top-bar widget, and (optionally)
# open LAN-scoped firewall rules.
set -euo pipefail

BIN_DIR="$HOME/.local/bin"
UNIT_NAME="omarchy-share.service"
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(dirname "$SCRIPT_DIR")"
PLUGIN_ID="io.omarchy.share"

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
install -m 0755 "$ROOT_DIR/target/release/omarchy-share"   "$BIN_DIR/omarchy-share"
install -m 0755 "$ROOT_DIR/target/release/omarchy-shared"  "$BIN_DIR/omarchy-shared"
install -m 0755 "$ROOT_DIR/target/release/omarchy-share-portal" "$BIN_DIR/omarchy-share-portal"
install -m 0755 "$ROOT_DIR/gui/omarchy-share-gui.py"       "$BIN_DIR/omarchy-share-gui"
if ! command -v wl-copy >/dev/null 2>&1 || ! command -v wl-paste >/dev/null 2>&1; then
  echo "⚠ wl-clipboard missing — clipboard sync needs it:  sudo pacman -S wl-clipboard"
fi
echo "✓ installed to $BIN_DIR"

# 3. Portal backend .portal file (RemoteDesktop injection on Hyprland).
"$BIN_DIR/omarchy-share-portal" --install
systemctl --user restart xdg-desktop-portal 2>/dev/null || true
echo "✓ portal backend registered"

# 4. User systemd unit (graphical-session.target — Omarchy convention).
mkdir -p "$HOME/.config/systemd/user"
install -m 0644 "$SCRIPT_DIR/omarchy-share.service" "$HOME/.config/systemd/user/$UNIT_NAME"
systemctl --user daemon-reload
systemctl --user enable --now "$UNIT_NAME" 2>/dev/null || true
echo "✓ systemd user unit enabled"

# 5. Top-bar widget (Quickshell plugin).
PLUGIN_DIR="$HOME/.config/omarchy/plugins/$PLUGIN_ID"
rm -rf "$PLUGIN_DIR"                     # copies only (no symlinks allowed)
cp -r "$ROOT_DIR/extensions/omarchy-share-bar" "$PLUGIN_DIR"
if command -v omarchy-shell >/dev/null 2>&1; then
  omarchy-shell shell rescanPlugins 2>/dev/null || true
fi
if command -v omarchy >/dev/null 2>&1; then
  omarchy plugin enable "$PLUGIN_ID" 2>/dev/null || true
  omarchy bar put "$PLUGIN_ID" --section right 2>/dev/null || true
fi
echo "✓ top-bar widget installed ($PLUGIN_ID)"

# 6. Desktop entry for the management app.
mkdir -p "$HOME/.local/share/applications"
cat > "$HOME/.local/share/applications/omarchy-share.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Omarchy Share
Comment=Share keyboard, mouse and clipboard between Omarchy computers on the LAN
Exec=$BIN_DIR/omarchy-share-gui
Icon=input-keyboard
Terminal=false
Categories=Utility;Network;System;
StartupWMClass=io.omarchy.share
EOF
echo "✓ desktop entry installed"

# 7. Firewall (optional, interactive).
if command -v ufw >/dev/null 2>&1; then
  if sudo -n true 2>/dev/null || [ "$(id -u)" = 0 ]; then
    read -r -p "Open LAN-scoped firewall rules for Omarchy Share? [y/N] " ans
    if [[ "$ans" =~ ^[Yy]$ ]]; then
      "$BIN_DIR/omarchy-share" firewall allow-lan --apply || echo "⚠ firewall rules not applied"
    fi
  else
    echo "ℹ Firewall: to open LAN-scoped ports run:  omarchy-share firewall allow-lan --apply"
  fi
fi

echo
echo "✅ Omarchy Share installed."
echo "   Decide the role with:  omarchy-share set-role server   (keyboard/mouse machine)"
echo "                        omarchy-share set-role client   (controlled machine)"
echo "   Then pair:  client: omarchy-share pair connect <name>   server: omarchy-share pair approve <pair_id>"
echo "   Diagnose:   omarchy-share doctor"
echo "   Top bar:    click the 🖮 icon — or open Omarchy Share from the app launcher"