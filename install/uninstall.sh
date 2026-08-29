#!/bin/bash
# omarchy:summary=Uninstall Omarchy Share
set -euo pipefail

BIN_DIR="$HOME/.local/bin"
UNIT="$HOME/.config/systemd/user/omarchy-share.service"

systemctl --user disable --now omarchy-share 2>/dev/null || true
rm -f "$UNIT" "$BIN_DIR/omarchy-share" "$BIN_DIR/omarchy-shared"
rm -f "$XDG_RUNTIME_DIR/omarchy-share/omarchy-share.sock" 2>/dev/null || true

echo "Omarchy Share removed (user config kept at ~/.config/omarchy-share)."
echo "To remove configuration too:  rm -rf ~/.config/omarchy-share"