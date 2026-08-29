# Omarchy Share — Implementation Plan (Phase 3+)

Follows the spec's phases. Every phase ends with a verifiable gate. The risk
spike (P4) intentionally comes before the full client UI so that the one
unknown — client-side input injection on Hyprland — is proven early.

## P0 — Repo & scaffolding
- [x] git repo, branch `feature/omarchy-share`
- [x] docs/RESEARCH.md (feasibility + evidence)
- [x] docs/ARCHITECTURE.md
- [x] docs/REFERENCES.md (similar-solutions borrow analysis)
- [x] .gitignore, README skeleton
- [x] Rust workspace layout (`crates/omarchy-share` lib+CLI, `crates/omarchy-shared` daemon), `cargo test` green (17 tests)

## P1 — Spine: config + daemon + CLI + systemd ✅
- [x] config.toml load/save/validate (typed, TOML, atomic 0600 writes) + unit tests
- [x] daemon with unix-socket JSON-RPC, single-instance guard, pid file
- [x] `omarchy-share status|start|stop|restart|doctor|set-role|set-clipboard|devices|firewall|logs` wired to RPC
- [x] `omarchy-share.service` unit (graphical-session.target) + install/uninstall scripts
- [x] Deskflow adapter: binary detection, version, settings+layout generation
      (verified: `externalConfig=true` + `externalConfigFile` is what Deskflow honors)
- [x] Engine supervision with backoff restart; verified end-to-end on this box:
      set-role server → daemon auto-starts → deskflow-core server runs on Hyprland
- [x] `doctor` runs green (portal InputCapture check, avahi, ufw, LAN, ports)
- [ ] GUI (GTK4) — scheduled P7

## P2 — Discovery + pairing + control channel ✅
- [x] Avahi announce (avahi-publish child, role-change restart) + browse
      (avahi-browse -rpt child, semicolon+quoted-TXT parsing, IPv4 prefer, lo/tailscale filter)
- [x] TLS control channel 24881 (rustls + self-signed identity certs, SHA-256 pin)
- [x] Pairing state machine (Pending/Trusted/FingerprintMismatch, expiry, approve/reject,
      persistent trust, revoke via devices remove)
- [x] IPC: browse_list / pair_list / pair_connect / pair_approve / pair_reject
- [x] CLI: `browse`, `pair list|connect|approve|reject`
- [x] **Gate passed (loopback, two daemons)**: discover → connect → pending → approve →
      trust persisted both sides → trusted reconnect without re-approval;
      unknown device stays pending (no control); reject leaves it untrusted.
      Client engine start reports expected "needs paired server" until P4.

## P3 — Deskflow adapter, server mode first
- `DeskflowManager` trait + server implementation:
  settings INI + layout generation (topology), spawn `deskflow-core server -s`,
  supervision/backoff, journald logs (never input content)
- server role end-to-end: physical machine A shares its keyboard;
  local test: client connects (see P4) and `hyprctl cursorpos` moves
- Gate: server starts on this box (already proven in research), restarts cleanly

## P4 — RISK SPIKE: client injection on Hyprland ⚠️
Reference implementations exist (see docs/REFERENCES.md): hyprwm PR #308
(draft) and gac3k/xdg-desktop-portal-hypr-remote (complete, unlicensed,
reference-only). Ours is an original implementation of the same interface.
- Build `omarchy-share-portal-backend` (Rust; `reis` pure-Rust libei/libeis
  or libeis FFI fallback + `wayland-client`/`wayland-protocols-wlr`):
  - `~/.local/share/xdg-desktop-portal/portals/omarchy-share.portal` +
    session-bus service `org.freedesktop.impl.portal.desktop.omarchy-share`
  - implement `org.freedesktop.impl.portal.RemoteDesktop` (CreateSession /
    SelectDevices / Start / ConnectToEIS + devices-change signals)
  - EIS server per session → bridge to
    `zwlr_virtual_pointer_v1` + `zwp_virtual_keyboard_v1`
  - in-process EIS test client (reis/liboeffis) to validate the bridge
    before touching deskflow
- **Gate (go/no-go)**: `deskflow-core client` against a local server
  initializes its injection session (no more “no such interface”), and a
  synthesized barrier crossing moves the real cursor (`hyprctl cursorpos`).
  Modifier keys (CTRL/SHIFT/ALT/SUPER, lan-mouse wlroots-receiving caveat)
  and absolute-coordinate/output mapping explicitly in the test matrix.
- Fallback if portal plumbing proves unstable: patch deskflow-client
  (same EIS→virtual-bridge logic, in-process; GPL, maintain as AUR-style
  package with patch). Document decision at spike start/end.

## P5 — Client mode + topology + clipboard
- client role E2E: discover server cards, connect, keyboard/mouse flow over
  the barrier (local loopback + real key injection validation)
- topolog UI (N/E/S/W per device) → layout regeneration with backup
- clipboard sync (wl-copy/wl-paste, watch + push over control channel),
  A→B and B→A text incl. Unicode/Chinese/multiline tests
- Gate: spec §12/§18 clipboard + injection checks pass locally (loopback)

## P6 — Hardening + doctor
- recovery paths (§10 of ARCHITECTURE): crash, network change, suspend/resume
  (logind PrepareForSleep), Hyprland restart, duplicate prevention
- `doctor` full checklist + `--json`; ufw rules (doc + optional `--allow-lan`)
- config validation strictness, TLS fingerprint seeding into deskflow DBs
- Gate: chaos script (kill deskflow, suspend sim, IP change) auto-recovers

## P7 — UI (GTK4) + packaging + docs
- role selection, status screen, device cards + manage/revoke, screen layout,
  clipboard toggle, doctor view (spec screens §4/§6/§7/§8)
- install.sh (link desktop file, systemd unit enable, `omarchy plugin validate`
  NOT applicable — app, not bar plugin), uninstall.sh
- README.md, docs/INSTALL.md, docs/TROUBLESHOOTING.md, docs/SECURITY.md
- final 2-machine manual acceptance (spec §18): uses machine B on this LAN
  (192.168.1.x; identify the second Omarchy box during testing)

## DoD mapping
Spec §24 items 1–14 map to: P7 install (§1-2), P2 discovery (§4), P2 pairing
(§5), P3/P4 mouse+kbd (§6-8), P5 clipboard (§9), P7 reboot persistence (§10),
P6 reconnect (§11), P6 doctor (§12), P2 revoke (§13), all LAN-only (§14).

## Risks
| Risk | Mitigation |
|---|---|
| Portal backend EIS↔wlr bridging flaky (P4) | Spike first; loopback `hyprctl cursorpos` oracle; fallback = client patch |
| Modifier keys (CTRL/SHIFT/ALT/SUPER) not applied on Hyprland receiving (known wlroots-side caveat, lan-mouse README) | P4 test matrix includes modifiers via focused test client; if broken, evaluate EIS keymap/modifier path or Hyprland-specific handling |
| Absolute pointer / output mapping across monitors (libei region↔wl_output gap) | MVP maps client screen → primary output logical coords; `hyprctl monitors` geometry used |
| Deskflow wayland quirks (cursor warp, libeis crash bugs #9423/#9499 upstream) | Pin tested version 1.26.0-2; confinement: restart-on-crash; document |
| wl-paste watch unavailable | Polling fallback; `wl-clip-persist` optional |
| ufw blocks LAN by default | doctor + scoped `allow-lan` helper; docs |
| No second Omarchy machine available for final acceptance | Loopback integration tests cover injection; identify machine B during testing |
| Avahi on IPv6-only tailscale0 noise | Filter by interface/IPv4 in discovery; ignore non-LAN entries |

## Effort (rough)
P1–P3: 1 pass. P4 spike: 1 focused session (highest risk). P5–P7: 2 passes.
Testing embedded per phase; final 2-machine test needs hardware access.