# Project State

## Omarchy Share (2026-08-29)

A software-KVM extension for Omarchy: one keyboard/mouse + bidirectional
clipboard between Omarchy machines on a LAN, orchestration layer over Deskflow.

### Status: P0–P2 complete (spine + discovery + pairing); P4 risk spike next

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

### Next actions
1. **P4 spike: RemoteDesktop portal backend** (the go/no-go gate) —
   client injection on Hyprland; `reis` (pure-Rust libei/libeis) or libeis FFI,
   wlr-virtual-pointer + virtual-keyboard against Hyprland
2. P3/P5: client engine E2E (B currently exits code 5 — deskflow-client
   cannot inject until the portal backend exists), clipboard, topology UI
3. P6 hardening; P7 GTK4 UI

### Gotchas / lessons stored here for reuse
- `pkill -f omarchy-shared` matches the invoking shell — use pid files / exact pids.
- Deskflow settings INI values are case-sensitive key paths (`[server]` etc.).
- Engine supervision auto-starts at daemon boot; client start without a
  paired server fails with a clear message (expected until P2/P5).
- Smoke-test with isolated `XDG_CONFIG_HOME=/tmp/...` and
  `OMARCHY_SHARE_DESKFLOW_BIN=/tmp/deskflow-root/usr/bin`; clean via pid file.
- **avahi-browse -p output is SEMICOLON-separated** (not tab), and its TXT
  records arrive as one quoted, space-separated blob: `"ver=1" "role=…"`.
  `avahi-publish` has NO interface flag in 0.8 (publishes everywhere; browse
  filters lo/tailscale and prefers IPv4).
- The daemon's browse thread must actually `spawn_browse` (easy to forget),
  and child `wait()` must run on a separate watcher thread.
- Control channel binds the LAN IP (least privilege) with 0.0.0.0 fallback;
  the pairing client connects with a 300s socket timeout (approval can take
  a while); idle trusted sessions use a 15s timeout and just drop.
- Pairing UX is CLI-driven for now (pair list/approve); desktop Allow/Reject
  notification comes with the P5/P7 UI.

Status: active