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

## P4 — RISK SPIKE: client injection on Hyprland ✅ (gate passed)
Reference implementations exist (see docs/REFERENCES.md): hyprwm PR #308
(draft) and gac3k/xdg-desktop-portal-hypr-remote (complete, unlicensed,
reference-only). Ours is an original implementation of the same interface.
- [x] `omarchy-share-portal` crate (Rust): libeis FFI host (C library
      not reis — reis is an incomplete low-level protocol crate),
      `wayland-client` 0.31 + wayland-scanner proc macros for
      `zwp_virtual_keyboard_unstable_v1` + `zwlr_virtual_pointer_unstable_v1`
      (XMLs vendored), xkbcommon keymap → memfd, zbus 5 impl of
      `org.freedesktop.impl.portal.RemoteDesktop`
- [x] `.portal` user file + session-bus service
      (`org.freedesktop.impl.portal.desktop.omarchy-share`)
- [x] **Gate PASSED (scripted, this box)**: client no longer sees “no such
      interface”; full session: ConnectToEIS fd → eis client connect →
      seat bind (pointer+keyboard) → devices → 35KB keymap delivered →
      deskflow client connects to the deskflow server and stays up, zero
      libei errors.
- [ ] Residual (hardware-dependent): physical barrier crossing → cursor
      move (`hyprctl cursorpos`) — needs a real pointer event; uinput needs
      a udev rule (input group already granted). Deferred to the 2-machine
      acceptance; all protocol layers proven.
- Notes that may bite later: deskflow `ConnectToEIS` is case-sensitive
  (`ConnectToEIS`, not `ConnectToEis`); libei event numbers are 1,2,3,
  90,91,100,200… (SYNC=91 not 90!); `configure_size` needs
  `EIS_DEVICE_TYPE_PHYSICAL`; single-instance lock is global across
  deskflow-core modes (`--new-instance` to run server+client together).

## P5 — Client mode + topology + clipboard ✅
- [x] Portal backend supervised by the daemon on client role (spawn/restart/
      stop), so deskflow-client boots its injection session automatically
- [x] Deskflow client cert auto-generation (rcgen → deskflow.pem) when TLS on
- [x] `--new-instance` on the engine so server+client can coexist
- [x] Persistent control session (client ↔ server) w/ 500ms tolerant polling
      (no 15s-drop reconnect churn)
- [x] Clipboard sync (wl-paste poll + wl-copy apply, ≥600ms, loop prevention
      via last_applied hashing, 512KB cap): **verified both directions on the
      box** — A→B "中文 ✅" and B→A applied, applies bounded (no echo loop)
- [x] Topology CLI (`devices set-topology <id> <dir>`) → config + layout
      regeneration + engine restart (verified: `left = omarchy-b` in layout)
- [x] Engine restart on pairing approve (layout gains the new client screen)
- [ ] GTK4 "screen layout" UI — P7
- Gate passed on loopback: EIS session + keymap + deskflow client ↔ server
  TCP established under the daemon; clipboard Unicode/multiline both ways

## P6 — Hardening + doctor ✅
- [x] deskflow TLS fingerprint seeding: pairing now exchanges each side's
      deskflow engine cert fingerprint (control channel) and seeds deskflow's
      trusted-servers/trusted-clients DBs (`v2:sha256:` lines); both roles
      get a stable deskflow.pem at daemon startup; verifyCertFingerprint is
      strict (empty DB rejects) so this makes check_peers=true usable
- [x] Suspend/resume: logind PrepareForSleep monitor → engine restart
- [x] Network change: LAN-IP monitor → engine reconfig + restart
- [x] Pending-pairing sessions are isolated from clipboard channels
      (untrusted sessions never receive data) — closes a leak found during
      seeding work
- [x] doctor: portal backend name-ownership check (client role)
- [x] chaos.sh: engine kill-9 → auto-restart; portal kill-9 → auto-restart;
      role switch; doctor — **6/6 PASS on the box**
- [ ] 2-machine verification of the full seeding → TLS-acceptance path
      (mechanism unit-tested + Welcome-path proven live; approve-path file
      write to re-verify on hardware)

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