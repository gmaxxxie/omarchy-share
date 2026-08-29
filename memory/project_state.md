# Project State

## Omarchy Share (2026-08-29)

A software-KVM extension for Omarchy: one keyboard/mouse + bidirectional
clipboard between Omarchy machines on a LAN, orchestration layer over Deskflow.

### Status: ALL phases (P0–P7) implemented. Remaining: 2-machine physical acceptance
- chaos.sh 6/6 PASS; seeding mechanism unit+live verified; suspend/network monitors in

### Key verified facts (from Phase 1 research, don't re-derive blindly)
- **Deskflow server on Hyprland WORKS** (empirically, this box); **client on
  Hyprland is BLOCKED** — needs `org.freedesktop.impl.portal.RemoteDesktop`,
  which xdg-desktop-portal-hyprland does NOT implement (hyprwm PR #308 is an
  open draft). Our extension must ship its own RemoteDesktop portal backend
  (libeis/EIS + wlr-virtual-pointer/virtual-keyboard). This is the P4 risk spike.
- Deskflow 1.26 config mechanics (learned the hard way):
  - `-s <path>` = **full settings file path** (QSettings INI), NOT a dir.
  - Server layout is only read from `server.externalConfigFile` when
    **`server.externalConfig=true`** is set in the settings INI.
  - Layout syntax: `section: screens/links/options` with explicit `end`,
    `protocol = barrier` in options; client address key = `client/remoteHost`.
- Omarchy conventions: daemon = user systemd unit on `graphical-session.target`;
  GUI app autostart = `o.launch_on_start(...)` in `~/.config/hypr/autostart.lua`;
  firewall = LAN-CIDR-scoped ufw rules (see `omarchy-install-service-sunshine`).

### Architecture (accepted)
Rust workspace: `crates/omarchy-share` (lib + CLI) + `crates/omarchy-shared`
(daemon) + portal backend later. Config `~/.config/omarchy-share/config.toml`;
generated deskflow files isolated under `.../deskflow/`; control channel
TCP 24881 (P2); engine 24800; avahi `_omarchy-share._tcp` (P2).

### Remaining before release
1. **2-machine physical acceptance** (spec §18 checklist): real barrier
   crossing -> cursor move (the one hardware-dependent gap), clipboard
   timing on real hosts, reboot persistence, unpaired-device rejection
   live, TLS check_peers=true live mutual accept (seeding approval-path
   verified at unit level + Welcome-path live)
2. Optional polish: impl-portal `Session.Close`, visual refresh of the bar
   widget states, packaging (PKGBUILD) if distributing publicly

### Bar widget / GUI notes
- Plugin id io.omarchy.share (bar-widget), lives in
  extensions/omarchy-share-bar; app = gui/omarchy-share-gui.py (GTK4/Adwaita).
  GUI reads OMARCHY_SHARE_SOCK override (handy for testing against isolated
  daemons).

### Earlier gotchas (still valid)
- `pkill -f omarchy-shared` matches the invoking shell itself — use exact pids/pid files.
- Deskflow settings INI key paths are case-sensitive (`[server] externalConfig=true` etc.).
- Smoke tests: isolated `XDG_CONFIG_HOME=/tmp/…` + `OMARCHY_SHARE_DESKFLOW_BIN`.
- avahi-browse -p output is SEMICOLON-separated, TXT records arrive as ONE quoted
  space-separated blob (`"ver=1" "role=…"`); avahi-publish has NO interface flag.
- The daemon browse thread must actually spawn avahi-browse and wait() on a
  separate watcher thread.
- Control channel binds the LAN IP (least privilege), 0.0.0.0 fallback; pairing
  client uses a 300s socket timeout; idle sessions 15s then drop.
- Pairing UX is CLI-driven for now; GTK4 Allow/Reject dialog comes with P5/P7.
- `omarchy-share-portal --install` → ~/.local/share/xdg-desktop-portal/portals/
- Run as user transient unit: `systemd-run --user --unit=osportal --collect
  --setenv=WAYLAND_DISPLAY=wayland-1 --setenv=XDG_RUNTIME_DIR=/run/user/$(id -u)
  <bin>` (plain nohup/& children get reaped by this harness — always use
  systemd-run or systemctl for long-lived stuff here)
- `systemctl --user restart xdg-desktop-portal` so the frontend re-scans
  .portal files
- deskflow client: `deskflow-core client --new-instance -s <settings>`
  (settings: `[core] coreMode=client`, `[client] remoteHost=…`, tls off,
  logLevel=TRACE; needs a pre-existing tls/deskflow.pem when tls on)
- Verified flow: CreateSession→SelectDevices→Start→ConnectToEIS(fd)→EIS
  connect→seat bind→pointer+keyboard+keymap→client connects to server
- Gotchas: `ConnectToEIS` (case, zbus needs #[zbus(name=…)]); libei event
  numbers SYNC=91 (not 90), SEAT_BIND=3; configure_size needs TYPE_PHYSICAL;
  deskflow single-instance lock is global → use --new-instance for
  server+client on one box; TLS needs existing cert (server self-generates,
  client does not).

Status: active