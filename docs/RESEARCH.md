# Omarchy Share — Phase 1 Research

Verified on the target machine on 2026-08-29. All claims below were checked
against the live system, the installed packages, upstream repositories, or an
empirical run; nothing is assumed from memory.

## 1. Environment snapshot

| Item | Verified value |
|---|---|
| OS | Omarchy 4.0.1 (`ID=omarchy`, `ID_LIKE=arch`) |
| Compositor | Hyprland 0.56.2 (tag v0.56.2, efb5099378) |
| Session | Wayland (`WAYLAND_DISPLAY=wayland-1`) |
| Omarchy CLI | `omarchy version` → `4.0.1-1` |
| XDG Desktop Portal | xdg-desktop-portal 1.22.1-2 |
| Hyprland portal backend | xdg-desktop-portal-hyprland 1.4.1-1 |
| libei / libeis | libei 1.6.0-1 (both `libei.so` and `libeis.so`, headers at `/usr/include/libei-1.0/`) |
| libportal | 0.10.0-1 |
| wayland-protocols | 1.49-1 (`wayland-scanner` present) |
| wl-clipboard | 2.3.0-1 (`/usr/bin/wl-copy`, `/usr/bin/wl-paste`) |
| mDNS | `avahi-daemon` system service **active**; `avahi-publish` / `avahi-browse` installed |
| Firewall | **ufw active**, default input policy DROP; multicast UDP `224.0.0.0/4` allowed inbound |
| LAN | `wlp2s0` UP, `192.168.1.20/24` (IPv4) + GUA/link-local IPv6; `enp1s0f0` DOWN; `tailscale0` present but **not used by this project** |
| Toolchains | Rust 1.98.0 / cargo 1.98.0 (system), Python 3.14 + PyGObject 3.56.3 + GTK4 4.22.4, deno, node |
| Deskflow package | **deskflow 1.26.0-2 in the official `extra` repo** (no AUR needed); depends on `libei`, `libportal`, Qt 6 |
| Ports | 24800 (deskflow) and 24881 (candidate control port) are free; 22,53,139,445,631,22000,7890-92,8384,9090 in use |

## 2. Omarchy extension conventions (inspected, not invented)

Omarchy has **no general-purpose "app extension" framework**. It has several
well-defined extension points; a full application plugs in by following the
same conventions:

1. **Shell plugins (Quickshell)** — `manifest.json` (schemaVersion 1) + QML.
   Installed with `omarchy plugin add <git-url> --enable` into
   `~/.config/omarchy/plugins/<plugin-id>/`; validated by
   `omarchy plugin validate <folder>`. Real example inspected:
   `/home/max/Documents/omarchy-pomodoro-plugin` (manifest, Service.qml,
   BarWidget.qml, Panel.qml, install.sh). Panel UI components live in
   `/usr/share/omarchy/shell/Ui/Panel*.qml` (e.g. `PanelController`,
   `PanelHero`, `PanelActionButton`, `PanelSlider`).
   → Suitable for bar widgets / small popups, not for a full settings app.
2. **Hooks** — `~/.config/omarchy/hooks/<event>.d/` (e.g. `post-boot.d`),
   installed via `omarchy hook install <event> <script>`. Runner executes a
   flat `~/.config/omarchy/hooks/<event>` file first.
   → Alternative autostart path (session-start scripts).
3. **Autostart / session services** — the established Omarchy pattern is
   **user `systemd` units wired into `graphical-session.target.wants`**
   (verified live: bt-agent, omarchy-fcitx5, omarchy-sleep-lock,
   omarchy-crash-watch, voxtype …). XDG autostart `.desktop` files under
   `~/.config/autostart/` also exist for GUI apps.
   → **Autostart mechanism chosen for the daemon.**
4. **CLI** — `omarchy` dispatches to `omarchy-*` binaries inside its own
   package dir (`/usr/share/omarchy/bin`, read-only). The dispatcher does not
   scan user dirs (inspected `/usr/share/omarchy/bin/omarchy`).
   → A standalone `omarchy-share` binary with `status/start/stop/…`
   subcommands (the spec's proposed shape) is the correct convention-compatible
   design; it must not be installed into `/usr/share/omarchy`.
5. **Configuration** — user-owned config lives under `~/.config/omarchy/` and
   `~/.config/<app>`. XDG is respected.
   → Omarchy Share config will live in `~/.config/omarchy-share/`.

## 3. Deskflow — Wayland reality (the make-or-break question)

### 3.1 Architecture of Deskflow 1.26 Wayland support (from source, cloned
`github.com/deskflow/deskflow` at master, tags referenced in code comments)

- Linux platform selection: `isWayland() → EiScreen`, else X11 screen
  (`src/lib/deskflow/ServerApp.cpp:399-402`, `ClientApp.cpp:119`).
- `EiScreen(isPrimary, events, usePortal)` hard-codes `usePortal = true` on
  Linux for **both** server and client:
  - **Server** (`isPrimary=true`) → `PortalInputCapture`
    (XDP `org.freedesktop.portal.InputCapture`) to grab physical input.
  - **Client** (`isPrimary=false`) → `PortalRemoteDesktop`
    (XDP `org.freedesktop.portal.RemoteDesktop`) to inject input.
  - `usePortal=false` (libei socket backend, `ei_setup_backend_socket`) exists
    but is **dead code on Linux** — no config escape hatch in 1.26.
- Clipboard: `EiClipboard` over EIS. Upstream Wayland matrix
  (github.com/deskflow/deskflow/discussions/7499): input-capture clipboard
  access exists only via the **V2 portals** (GNOME ≥ 50, KDE Plasma ≥ 6.7.1),
  i.e. **no clipboard via Deskflow on Hyprland**. 

### 3.2 Upstream Wayland support matrix (verified)

- Deskflow Wayland requires GNOME ≥ 46 or KDE Plasma ≥ 6.1 out of the box.
- **Hyprland**: `xdg-desktop-portal-hyprland` merged `InputCapture` support
  (hyprwm/xdg-desktop-portal-hyprland#259 closed via PR #268;
  installed 1.4.1 announces
  `…ScreenCast;GlobalShortcuts;InputCapture` — verified live by D-Bus
  introspection). **RemoteDesktop is NOT implemented** (hyprwm PR #308 is an
  open draft; not present in 1.4.1 or 1.4.1-1).
- Deskflow issue #8665 (Hyprland) closed 2026-08-11: a user confirmed a
  Deskflow **server** works on Hyprland 0.56 + current xdp portals; the
  maintainer recommends **lan-mouse** (Hyprland-capable mouse-only tool) while
  Hyprland portal support was missing — evidence the portal gap is the only
  blocker on the client side.
- ArchWiki (Deskflow): Wayland requires GNOME 46 / KDE 6.1+ for input capture.

### 3.3 Empirical tests performed on this machine (deskflow 1.26.0 from `extra`, run from a scratch dir)

```
$ deskflow-core server  -s <dir>   (settings: coreMode=server, layout config in synergy format)
INFO: using ei screen for wayland
IPC: started server, waiting for clients
WARNING: no input capture pointer barriers found        ← normal: no client screens yet
```
→ **Server mode on Hyprland works** (Input Capture portal initialized, no errors).

```
$ deskflow-core client 192.168.1.20 -s <dir>
INFO: using ei screen for wayland
ERROR: failed to initialize remote desktop session:
GDBus.Error:org.freedesktop.DBus.Error.InvalidArgs: 无此接口 "org.freedesktop.portal.RemoteDesktop"
```
→ **Client mode on Hyprland currently fails**: no installed portal backend
implements `org.freedesktop.impl.portal.RemoteDesktop`.

### 3.4 Verification infrastructure insight

`hyprctl cursorpos` is available, so the client injection path
(portal backend → wlr virtual pointer) can be **integration-tested locally on
one machine**: run a Deskflow server and client on the same host over
loopback, warp the cursor across the barrier, and assert `hyprctl cursorpos`
moves. This de-risks the hardest component without waiting for a second
physical machine.

## 4. Feasibility verdict

| Capability | Status | Evidence |
|---|---|---|
| Deskflow **server** on Hyprland (keyboard machine) | ✅ **Works** | empirical run §3.3; upstream user report |
| Deskflow **client** on Hyprland (controlled machine) | ❌ **Blocked** today | empirical run §3.3: no RemoteDesktop portal backend |
| Fix for the client gap | 🔧 **Build a small `org.freedesktop.impl.portal.RemoteDesktop` backend** in the extension: libeis (server side) + `zwlr_virtual_pointer_v1` / `zwp_virtual_keyboard_v1` against Hyprland (both protocols confirmed present in Hyprland 0.56 binary). Same approach as hyprwm PR #308 (unmerged upstream). No deskflow fork required. User-level `.portal` files (`~/.local/share/xdg-desktop-portal/portals/`) + session-bus service = **no root needed**. |
| Clipboard via Deskflow on Hyprland | ❌ Not available (V2 portals only) | upstream matrix §3.1 |
| Clipboard sync | 🔧 **Own channel** (bidirectional, over the encrypted control connection, using `wl-copy`/`wl-paste`) | spec-compliant: clipboard is not "input sharing protocol" |
| LAN discovery | ✅ Avahi present + verified (`avahi-publish` / `avahi-browse` round-trip incl. IPv4 on wlp2s0) | §1 |
| TLS/pairing | ✅ Deskflow TLS is default-on; fingerprint DBs at `<settingsPath>/tls/trusted-{servers,clients}`; we add our own explicit allow/deny control plane on top | source §3.1 |
| Firewall | ⚠️ ufw default-DROP inbound → extension must document / optionally configure LAN-subnet allow rules for TCP 24800 + control port | §1 |
| Autostart/duplicates/session-end | ✅ user systemd unit + `graphical-session.target` (Omarchy's own convention) | §2.3 |

**Overall: FEASIBLE**, with one significant engineering lift: the Hyprland
RemoteDesktop portal backend for client-side input injection. Everything else
uses stock, verified mechanisms.

## 5. Key decisions

1. **Engine**: Deskflow 1.26.0 (official `extra`). Never fork unless the
   portal-backend path fails during the spike.
2. **Client injection on Hyprland**: custom XDP RemoteDesktop impl backend
   (libeis + wlr virtual pointer/keyboard protocols). If upstream merges
   PR #308-equivalent later, we drop ours.
3. **Clipboard**: own bidirectional sync over the control channel via
   wl-clipboard. Never log clipboard content.
4. **Discovery**: Avahi DNS-SD, service `_omarchy-share._tcp`, TXT: `ver`,
   `role`, `name`, `ctrlport`, `dfport`. Collision-resistant via the
   `omarchy-` namespacing (no existing convention conflicts).
5. **Control channel**: own TCP listener on **24881** (TLS, works without
   Internet), carrying pairing, trust management, topology metadata and
   clipboard sync. Deskflow engine keeps 24800.
6. **Session integration**: user systemd unit `omarchy-share.service` bound to
   `graphical-session.target` (auto-start, clean stop, no duplicates via
   single-instance lock + `systemd` semantics).
7. **Stack**: Rust workspace (daemon `omarchy-share` CLI + `omarchy-shared`
   daemon + portal backend) — typed, safe subprocess handling, `cargo test`
   for the required unit tests; **GTK4 (PyGObject) UI** app for the GUI.
8. **Config**: `~/.config/omarchy-share/config.toml` (user-owned; role,
   identity, trusted devices, topology, clipboard, ports, protocol version).
   Generated Deskflow files isolated under
   `~/.config/omarchy-share/deskflow/` (settings, layout, tls/) using
   Deskflow's `--settings <dir>` override, never mixed with user config.
9. **Verification without a 2nd machine**: server↔client loopback test with
   `hyprctl cursorpos` as the injection oracle; full 2-machine manual
   acceptance at the end (machine B available in the LAN: 192.168.1.68/.69
   devices seen; .68/.69 are phones/routers, no Omarchy host identified yet).

## 6. Sources

- https://github.com/deskflow/deskflow (source inspected: ServerApp.cpp,
  ClientApp.cpp, EiScreen.cpp, Settings.cpp, Settings.h, Config.cpp,
  FingerprintDatabase.cpp)
- https://github.com/deskflow/deskflow/discussions/7499 (Wayland matrix)
- https://github.com/deskflow/deskflow/issues/8665 (Hyprland closed, user OK)
- https://github.com/hyprwm/xdg-desktop-portal-hyprland/issues/259 (InputCapture
  closed via PR #268) and pull/308 (RemoteDesktop — open draft)
- https://wiki.archlinux.org/title/Deskflow (GNOME 46 / KDE 6.1+ for Wayland)
- https://github.com/feschber/lan-mouse (Hyprland-capable mouse-only tool;
  fallback reference for the wlr-virtual-pointer approach)
- Arch `extra` package deskflow 1.26.0-2 metadata (deps libei, libportal)
- Omarchy packages: `/usr/share/omarchy/` binaries, shell panel components,
  hooks + omarchy CLI dispatcher; example plugins
  (pomodoro, fcitx5-theme) on this machine