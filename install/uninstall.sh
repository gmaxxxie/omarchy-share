#!/bin/bash
# omarchy:summary=Uninstall Omarchy Share
set -euo pipefail

BIN_DIR="$HOME/.local/bin"
UNIT="$HOME/.config/systemd/user/omarchy-share.service"
PLUGIN_ID="io.omarchy.share"

systemctl --user disable --now omarchy-share 2>/dev/null || true
rm -f "$UNIT" \
      "$BIN_DIR/omarchy-share" \
      "$BIN_DIR/omarchy-shared" \
      "$BIN_DIR/omarchy-share-portal" \
      "$BIN_DIR/omarchy-share-gui"
rm -f "$HOME/.local/share/applications/omarchy-share.desktop"
rm -f "$HOME/.local/share/xdg-desktop-portal/portals/omarchy-share.portal"
rm -rf "$HOME/.config/omarchy/plugins/$PLUGIN_ID"
if command -v omarchy-shell >/dev/null 2>&1; then
  omarchy-shell shell rescanPlugins 2>/dev/null || true
fi
rm -f "$XDG_RUNTIME_DIR/omarchy-share/omarchy-share.sock" 2>/dev/null || true

echo "Omarchy Share removed (user config kept at ~/.config/omarchy-share)."
echo "To remove configuration too:  rm -rf ~/.config/omarchy-share"