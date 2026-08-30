#!/bin/bash
# omarchy:summary=Install Omarchy Share (LAN keyboard/mouse sharing)
# omarchy:requires-sudo=false
#
# Usage:
#   ./install.sh                    full install (default): portal backend + interactive firewall
#   ./install.sh --role server      server-only: skips the portal backend (never injects),
#                                   applies LAN-scoped firewall (inbound required)
#   ./install.sh --role client      client install: full, but skips the firewall prompt
#   add --no-gui                    skip the GTK management app + desktop entry
#
# Follows Omarchy service-install conventions (see omarchy-install-service-*).
set -euo pipefail

BIN_DIR="$HOME/.local/bin"
UNIT_NAME="omarchy-share.service"
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(dirname "$SCRIPT_DIR")"
PLUGIN_ID="io.omarchy.share"

ROLE=""
NO_GUI=0
SKIP_BUILD=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --role)
      ROLE="${2:-}"; shift 2 ;;
    --no-gui)
      NO_GUI=1; shift ;;
    --skip-build)
      # Use binaries already present under target/release (prebuilt deployment, no Rust needed).
      SKIP_BUILD=1; shift ;;
    -h|--help)
      sed -n '3,12p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *)
      echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
case "$ROLE" in
  ""|server|client) ;;
  *) echo "invalid --role: $ROLE (expected server|client)" >&2; exit 2 ;;
esac

echo "== Omarchy Share installer =="
[[ -n $ROLE ]] && echo "   role: $ROLE"
(( NO_GUI )) && echo "   --no-gui: skipping GTK app + desktop entry"
(( SKIP_BUILD )) && echo "   --skip-build: using prebuilt target/release binaries"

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

# 2. Build release binaries (server role skips the portal crate — it never injects).
if (( SKIP_BUILD )); then
  echo "Using prebuilt release binaries from target/release..."
  for b in omarchy-share omarchy-shared omarchy-share-portal; do
    [[ -x "$ROOT_DIR/target/release/$b" ]] || { echo "missing target/release/$b" >&2; exit 1; }
  done
elif [[ $ROLE == server ]]; then
  echo "Building release binaries (server role, skipping omarchy-share-portal)..."
  cargo build --release --manifest-path "$ROOT_DIR/Cargo.toml" -p omarchy-share -p omarchy-shared
else
  echo "Building release binaries (cargo build --release)..."
  cargo build --release --manifest-path "$ROOT_DIR/Cargo.toml"
fi

mkdir -p "$BIN_DIR"
install -m 0755 "$ROOT_DIR/target/release/omarchy-share"   "$BIN_DIR/omarchy-share"
install -m 0755 "$ROOT_DIR/target/release/omarchy-shared"  "$BIN_DIR/omarchy-shared"
if [[ $ROLE == server ]]; then
  # Role no longer needs the portal backend: drop it so a role change is explicit.
  rm -f "$BIN_DIR/omarchy-share-portal"
  rm -f "$HOME/.local/share/xdg-desktop-portal/portals/omarchy-share.portal"
else
  install -m 0755 "$ROOT_DIR/target/release/omarchy-share-portal" "$BIN_DIR/omarchy-share-portal"
fi
if (( NO_GUI )); then
  rm -f "$BIN_DIR/omarchy-share-gui"
else
  install -m 0755 "$ROOT_DIR/gui/omarchy-share-gui.py"       "$BIN_DIR/omarchy-share-gui"
fi
if ! command -v wl-copy >/dev/null 2>&1 || ! command -v wl-paste >/dev/null 2>&1; then
  echo "⚠ wl-clipboard missing — clipboard sync needs it:  sudo pacman -S wl-clipboard"
fi
echo "✓ installed to $BIN_DIR"

# 3. Portal backend .portal file (RemoteDesktop injection on Hyprland) — client only.
if [[ $ROLE != server ]]; then
  "$BIN_DIR/omarchy-share-portal" --install
  systemctl --user restart xdg-desktop-portal 2>/dev/null || true
  echo "✓ portal backend registered"
fi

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

# 6. Desktop entry for the management app (unless --no-gui).
if (( NO_GUI )); then
  echo "✓ desktop entry skipped (--no-gui)"
else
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
fi

# 7. Firewall.
apply_firewall() {
  "$BIN_DIR/omarchy-share" firewall allow-lan --apply || echo "⚠ firewall rules not applied"
}
if [[ $ROLE == server ]]; then
  # Inbound connections are required for the client — apply non-interactively
  # when possible, otherwise print the one-liner.
  echo "ℹ Server role: LAN inbound required for ports 24800/24881."
  if command -v ufw >/dev/null 2>&1 && { sudo -n true 2>/dev/null || [ "$(id -u)" = 0 ]; }; then
    apply_firewall
  else
    echo "ℹ Firewall: run  omarchy-share firewall allow-lan --apply"
  fi
elif [[ $ROLE == client ]]; then
  # Core flow is client-initiated outbound; no rule needed by default.
  echo "ℹ Client role: outbound-only — no firewall rule needed."
  echo "   (Optional: run  omarchy-share firewall allow-lan --apply  for server-pushed control messages.)"
else
  if command -v ufw >/dev/null 2>&1; then
    if sudo -n true 2>/dev/null || [ "$(id -u)" = 0 ]; then
      read -r -p "Open LAN-scoped firewall rules for Omarchy Share? [y/N] " ans
      if [[ "$ans" =~ ^[Yy]$ ]]; then
        apply_firewall
      fi
    else
      echo "ℹ Firewall: to open LAN-scoped ports run:  omarchy-share firewall allow-lan --apply"
    fi
  fi
fi

echo
echo "✅ Omarchy Share installed${ROLE:+ ($ROLE role)}."
echo "   Decide the role with:  omarchy-share set-role server   (keyboard/mouse machine)"
echo "                        omarchy-share set-role client   (controlled machine)"
if [[ $ROLE != server ]]; then
  echo "   Then pair:  client: omarchy-share pair connect <name>   server: omarchy-share pair approve <pair_id>"
fi
echo "   Diagnose:   omarchy-share doctor"
[[ $ROLE != server ]] && echo "   Top bar:    click the keyboard icon — or open Omarchy Share from the app launcher"
[[ $ROLE == server ]] && echo "   Top bar:    click the keyboard icon for status; pair from the remote client"