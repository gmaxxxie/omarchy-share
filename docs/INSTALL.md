# Installation

Two Omarchy machines on the same LAN, each running Omarchy 4.x with Hyprland.

## 1. Prerequisites

```bash
sudo pacman -S deskflow wl-clipboard   # both machines
```

Deskflow 1.26 ships in the official `extra` repository. `wl-clipboard` is used
for clipboard sync. Avahi (mDNS) is usually already installed; if not:
`sudo pacman -S avahi`, and make sure `avahi-daemon` is running.

The portal backend (client machines) needs these runtime pieces, all present
on Omarchy: `libei`, `libportal`, `xdg-desktop-portal-hyprland`,
`libxkbcommon`, `wayland-client`. No root is required for any Omarchy Share
component itself.

## 2. Install the extension

On **both** machines:

```bash
cd <checkout>/omarchy-share
./install/install.sh                # full: portal backend + interactive firewall
./install/install.sh --role server  # server-only (no portal, firewall applied)
./install/install.sh --role client  # client (portal kept, no firewall prompt)
```

This installs:

- `omarchy-share` (CLI), `omarchy-shared` (daemon), `omarchy-share-portal`
  (Hyprland RemoteDesktop portal backend), `omarchy-share-gui` (GTK4 app) →
  `~/.local/bin`
- the user systemd unit `omarchy-share.service`
  (auto-starts/stops with the Hyprland graphical session)
- the portal backend registration file (client injection, no root)
- the **top-bar widget** (🖮 icon, right section of the Omarchy bar):
  click to open the app, right-click for `doctor`
- a desktop entry for the management app
- optional LAN-scoped firewall rules (ufw)

Uninstall: `./install/uninstall.sh` (keeps your config).

## 3. Choose roles and pair

Machine **A** (has the physical keyboard/mouse):

```bash
omarchy-share set-role server
```

Machine **B** (wants to be controlled):

```bash
omarchy-share set-role client
omarchy-share browse            # should list Machine A
omarchy-share pair connect omarchy-a
```

Back on **A**:

```bash
omarchy-share pair list         # shows the pending request id
omarchy-share pair approve <pair-id>
```

Both machines now trust each other (control-channel pairing, TLS, persistent
until revoked with `omarchy-share devices remove <id>`). The sharing engine
starts automatically on both sides.

## 4. Using it

- Move the mouse off the right edge of A's screen (default topology) to
  control B; move it back from the left edge.
- Clipboard sync is on by default and bidirectional; toggle with
  `omarchy-share set-clipboard false`.
- Change where B sits relative to A:
  `omarchy-share devices set-topology <device-id> left|right|top|bottom`
  (or use the Devices page in the app).
- The top-bar icon shows: dimmed = daemon offline, normal = sharing,
  highlight = engine down.

## 5. Firewall

Omarchy's ufw defaults to DROP inbound. mDNS (discovery) is already allowed
(224.0.0.0/4). For input sharing you need inbound TCP on the engine port
(24800) and the control port (24881; adjust if you changed `ctrl_port`):

```bash
omarchy-share firewall allow-lan --apply     # scoped to private LAN ranges
```

`omarchy-share firewall status` verifies.

## 6. Verify

```bash
omarchy-share status
omarchy-share doctor     # both machines should end with READY
```