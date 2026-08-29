# Omarchy Share — Architecture (Phase 2)

## 1. Goal

Two Omarchy (Hyprland/Wayland) machines on the same LAN share one keyboard,
one mouse and a bidirectional clipboard, with zero manual networking. Deskflow
is the input engine; this project is the orchestration layer that makes it
safe and automatic.

```
Omarchy Share (control plane)            Deskflow (engine)
┌─────────────────────────────────┐      ┌───────────────────────┐
│ omarchy-share-gui   (GTK4 UI)   │      │ deskflow-core server  │
│ omarchy-share       (CLI)       │─────▶│   (keyboard machine)  │
│ omarchy-shared      (daemon)    │      │ deskflow-core client  │
│   ├─ discovery (Avahi mDNS)     │      │   (controlled machine)│
│   ├─ pairing/trust store        │      └──────────┬────────────┘
│   ├─ control channel (TLS)      │                 │ 24800/TCP
│   ├─ clipboard sync (wl-clip)   │                 │
│   └─ DeskflowManager adapter    │                 │
└───────────────┬─────────────────┘                 │
                │ client machines only              │
   omarchy-share-portal-backend (XDP RemoteDesktop  │
   impl: libeis → wlr virtual pointer/keyboard)     │
                │                                   │
        Hyprland compositor / XDG portals ◀─────────┘
```

## 2. Components

### 2.1 `omarchy-shared` (daemon, Rust)
- User systemd service `omarchy-share.service`, `graphical-session.target`.
- Owns `~/.config/omarchy-share/config.toml` (single writer; CLI/UI talk to
  it, never touch the file).
- Runs the role-specific **DeskflowManager** (server or client), the
  discovery agent, the control-channel listener/client, the trust store,
  clipboard sync, and restart-on-crash supervision.
- IPC: unix socket `$XDG_RUNTIME_DIR/omarchy-share.sock`, JSON-RPC
  (CLI + GUI clients).

### 2.2 `omarchy-share` (CLI, Rust)
`status | start | stop | restart | devices | pair | doctor | firewall | logs`.

### 2.3 `omarchy-share-portal-backend` (Rust, only on client machines)
- Implements `org.freedesktop.impl.portal.RemoteDesktop` on the session bus
  (`~/.local/share/xdg-desktop-portal/portals/omarchy-share.portal` +
  session-bus service — **no root**).
- Lets the XDP **frontend** enable `org.freedesktop.portal.RemoteDesktop`;
  Deskflow's `EiScreen` (client) then initializes its injection session.
- Runs an **EIS server (libeis)** for each session; translates EIS events
  (pointer motion/absolute, buttons, scroll, keyboard) into
  `zwlr_virtual_pointer_v1` + `zwp_virtual_keyboard_v1` objects on the
  Hyprland Wayland socket (both protocols verified present in Hyprland 0.56).
- Clipboard capability is intentionally **not** bridged (we do our own),
  so no clipboard data ever transits Deskflow/EIS on Wayland.

### 2.4 `omarchy-share-gui` (GTK4 via PyGObject)
- Apps windowed UI per spec: role selection, status, device cards, screen
  layout, clipboard toggle, manage/revoke devices, doctor view.
- Thin client of the daemon (JSON over the socket); no config parsing.

### 2.5 `DeskflowManager` (adapter boundary)
```rust
trait Deskflow {
    fn install_status() -> InstallStatus;      // present? repo version? executable?
    fn version() -> Result<Version>;
    fn generate_config(&self, cfg: &ShareConfig) -> Result<()>;
    fn start(&self)  -> Result<()>;            // spawn deskflow-core, watch
    fn stop(&self)   -> Result<()>;
    fn restart(&self) -> Result<()>;
    fn status(&self) -> ProcessStatus;         // pid, age, error state
    fn logs(&self)   -> Vec<LogLine>;          // journal, no keyboard/clipboard data
}
```
All deskflow shell-out lives here; safe `Command` construction (arg vectors,
no shell interpolation), timeouts on every spawn, journald logging.

## 3. State machine (daemon)

```
            ┌──────────┐  role chosen  ┌───────────┐
            │  unconfigured │─────────▶│ idle      │
            └──────────┘               └┬──────────┘
                                       │ start
                              ┌────────▼─────────┐
                    ┌────────▶│ running (server) │◀─────────┐
                    │         └──────────────────┘          │
    discover/pair  │   (or)   ┌──────────────┐   connect    │
    ┌──────────────┴─────────▶│ connecting   │─────────────▶│
    │ client                    (client)       │
    │                                        ┌─▼──────────┐
    │           crash / network change ─────▶│ recovering │──▶ running
    └────────────────────────────────────────┘            ┘
states: unconfigured → idle → running{server} | connecting → connected
        any → recovering (deskflow crashed, IP changed, resume) → running
```
- Single writer: daemon only. CLI/UI send commands and read status.
- Deskflow process supervision: inotify/pid liveness + restart with
  exponential backoff (max 5), duplicate-instance guard via lock file +
  deskflow's own single-instance check (`--new-instance` avoided).

## 4. Security model

Threat model: an attacker on the same LAN must not gain keyboard/mouse
control or clipboard data without explicit authorization.

| Rule | Mechanism |
|---|---|
| No silent control | Discovery advertises; connecting requires **pairing** (below) |
| First connection explicit | Control channel: pairing request → user **Allow/Reject** notification (GUI + `notify-send` fallback) |
| Persistent trust | `trusted_devices` in config.toml (device id, name, addr last seen, fingerprint) |
| Revocable | Device management UI / `pair remove` |
| Transport confidentiality | TLS on the control channel; Deskflow TLS on (default); fingerprints exchanged during pairing and seeded into Deskflow's `trusted-{servers,clients}` DBs |
| Least privilege | All processes run as the user. Portal backend runs as the session user (`.portal` in `~/.local/share/...`). No root for any operation. |
| No broad exposure | Daemon binds the **LAN interface IP** (`core/interface` for Deskflow; control listener binds same), never 0.0.0.0 beyond the subnet as configured |
| Clipboard isolation | Clipboard sync only to **paired** devices; content is never logged |
| No keyboard logging | Key events never logged, ever (Deskflow logs do not carry key data) |

### Pairing flow
```
Client daemon                     Server daemon              Server user
   │ mDNS discovers server          │                            │
   │ ctrl connect (TLS, CClientCert)│                            │
   │──────────────────────────────▶│ notify "Omarchy-B wants to  │
   │                                │ connect" (GUI dialog)      │
   │                                │◀── Allow ──────────────────┤
   │                                │ exchange fingerprints      │
   │◀───────────────────────────────│ store trust (both sides)   │
   │ send deskflow server address ──│ seed deskflow fingerprint  │
   │ deskflow client connects ─────▶│ deskflow server accepts    │
```
Unknown client (no trust, auto-reject policy) → denylist/ignore, logged
without content. Rejection is durable until revoked.

## 5. Discovery

- **Advertise** (both roles): daemon publishes
  `_omarchy-share._tcp` → port 24881, TXT: `ver=1`, `role=server|client`,
  `name=<hostname>`, `id=<uuid>`, `dfport=24800`.
  Implementation: `avahi-publish -s ...` as a supervised child (avahi
  confirmed working on this host); D-Bus (org.freedesktop.Avahi) as a
  follow-up if subprocess proves flaky.
- **Browse** (client role): `avahi-browse -rtp _omarchy-share._tcp` parsed by
  the daemon (strict parsing, unknown fields ignored, timeouts).
- Client UI shows cards: name, role, availability (mDNS present = available),
  address; only paired/available servers are connectable.
- No manual IP entry in MVP (advanced option documented as future work).

## 6. Configuration model

User-owned (never hand-edit generated files):
```toml
# ~/.config/omarchy-share/config.toml
schema_version = 1
role = "server"                       # server | client
identity = { name = "omarchy-a", id = "<uuid>" }
service = { ctrl_port = 24881, bind_interface = "" }   # "" = auto LAN iface
deskflow = { port = 24800, tls = true }
clipboard = { enabled = true }
[[trusted_devices]]
id = "<device-uuid>"
name = "omarchy-b"
fingerprint = "SHA256:..."
last_addr = "192.168.1.20"
paired_at = "2026-08-29T..."
topology = "right"                    # left|right|top|bottom (server role)
```
Generated, disposable (regenerated on change, validated first):
- `~/.config/omarchy-share/deskflow/deskflow-settings.conf` (INI, mode-specific)
- `~/.config/omarchy-share/deskflow/deskflow-server.conf` (synergy-style layout:
  `section: screens` / `section: links` / `section: options`, explicit `end`,
  `protocol = barrier`) — generated from identity + trusted topology
- `~/.config/omarchy-share/deskflow/tls/` (cert + fingerprint DBs)

## 7. Topology

Server layout is generated from the trusted-device list + per-device
`topology` relative position (default: **right**):
```
section: screens
    omarchy-a:
end
section: links
    omarchy-a:
        right = omarchy-b
        left  = omarchy-c
end
```
GUI: simple N/E/S/W picker per device; saving regenerates the layout (with
backup) and restarts only the deskflow subprocess if running.

## 8. Clipboard

- Enabled by default, toggle in UI (config `clipboard.enabled`).
- Text-only MVP: daemon watches `wl-paste --watch`-style change events
  (fallback: `wl-paste` polling at 500ms) and pushes UTF-8 text to paired
  peers over the control channel; inbound text is applied with `wl-copy`
  (and `wl-clip-persist` if present, else documented limitation).
- Clipboard content is transmitted only between **paired** devices and only
  over the TLS channel; never written to logs.

## 9. Process lifecycle / Hyprland integration

- `~/.config/systemd/user/omarchy-share.service`
  `[Install] WantedBy=graphical-session.target` (Omarchy's own convention,
  verified: fcitx5, voxtype, sleep-lock, crash-watch use it).
- `PartOf=graphical-session.target` so session end stops it cleanly; no
  orphaned deskflow children (KillMode=mixed, `ExecStop` kills deskflow-core).
- Restart policies: `Restart=on-failure`, plus daemon-level deskflow
  supervision with backoff; suspend/resume re-checks network + deskflow
  (connects again automatically; pairing survives IP change because trust is
  keyed by uuid+fingerprint, and discovered address is refreshed by mDNS).
- Duplicate prevention: systemd unit semantics + daemon single-instance
  unix-socket bind + deskflow single-instance check.

## 10. Failure handling

| Failure | Behavior |
|---|---|
| Server unavailable | Client shows retry card with backoff; no config churn |
| Client disconnect | Server marks device disconnected; reconnect on movement or explicit button |
| Deskflow crash | Daemon detects exit, restarts (backoff), logs (no input data) |
| IP change / roaming | mDNS re-discovery; control channel reconnects; trust retained |
| Suspend/resume | `systemd-logind` `PrepareForSleep` hook → re-validate deskflow + network on resume |
| Hyprland restart | Service keeps running (session stays); orphaned deskflow re-supervised |
| Config invalid | Daemon refuses to start, `doctor` reports exact field, keeps last good copy |

## 11. Doctor (diagnostics)

Checks (all from the daemon; human + `--json`):
Omarchy, Hyprland, Wayland, portal backend presence (client), deskflow
installed/version/executable, LAN interface+IP, avahi daemon + service
publish round-trip, control port bindability, ufw state + required rules,
role status (server listening / client connected), config validity, clipboard
tool availability, input injection capability (client: portal backend +
virtual protocols). `overall: READY | DEGRADED | BLOCKED`.

## 12. Ports / network

- TCP 24800 Deskflow engine; TCP 24881 control channel; mDNS UDP 5353
  (outbound browse + inbound multicast already allowed by ufw's
  `224.0.0.0/4` rule).
- ufw default-DROP inbound: extension documents (and optionally
  `omarchy-share firewall --allow-lan` with sudo) rules scoped to the LAN
  subnet (e.g. `ufw allow from 192.168.1.0/24 to any port 24800,24881 proto tcp`).
- No Internet dependency, no cloud, no Tailscale.

## 13. Testing strategy

- Unit (cargo test): config load/save + validation, role switch, pairing
  state transitions, discovery TXT/avahi-browse parsing, layout/topology
  generation → expected `section: links` text, deskflow config generation,
  process lifecycle helpers, allow/deny logic.
- Integration (local, scripted): server starts on this Hyprland box
  (empirical already); **loopback client injection** — run server + client on
  one machine, drive the pointer over the barrier, assert `hyprctl cursorpos`
  changes; clipboard A→B,B→A via wl-clipboard; unpaired-client rejection;
  kill/restart resilience; ufw rule dry-run output.
- Manual acceptance (2 physical Omarchy machines): spec §18 checklist.