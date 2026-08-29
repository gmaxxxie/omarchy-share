# Similar solutions — borrow analysis (surveyed 2026-08-29)

Sources verified by cloning/reading (paths under `/tmp/` at research time) or
fetching upstream pages.

## 1. The landscape (software KVM / input sharing)

| Project | What | State | Relevance for Omarchy Share |
|---|---|---|---|
| **Deskflow 1.26** | Input engine (chosen; official `extra`) | Active; GNOME/KDE Wayland + X11/Windows/macOS; **no built-in mDNS discovery** (verified in source: no mdns/avahi hits) | Engine. We add discovery/pairing/UI/orchestration it lacks |
| **Input Leap** (Barrier successor) | Same space, FreeBSD+; its devs confirmed (hyprwm#64): EIS + `RemoteDesktop.ConnectToEIS` + InputCapture portals are required on Wayland; **wlr-virtual-pointer is NOT used by it** | Active | Confirms the portal path is the only injection route for deskflow-class engines |
| **Barrier** | dead (X11 only) | Dead | — |
| **lan-mouse** (feschber) | Rust, GPL-3; **hyprland supported today**; kbd+mouse; gtk4-rs + libadwaita UI; rustls + webrtc-dtls P2P transport; crates: `input-emulation` (wlroots/libei/remote-desktop-portal/x11 backends), `input-capture` (layer-shell/libei), `input-event`; DNS resolution discovery | Active (0.11.0); user-reported working Hyprland↔Windows setups | Best product reference: backend stratification, Rust stack, UI toolkit choice, transport hardening |
| **Mousehop** | lan-mouse fork, rebranded (2026-04/05) | Fork | Ecosystem churn signal; not a tech reference |
| **waymon** (bnema) | Wayland mouse-over-network, SSH key transport, TUI | Small/new | Transport idea only; we stay LAN-TLS |
| **hyprKVM** (tenseleyFlow) | Hyprland "KVM switch" driven by workspace navigation, not input injection | 2★ | Different mechanism; not applicable |

## 2. The critical layer: RemoteDesktop portal backends for Hyprland

| Source | What | Verdict |
|---|---|---|
| hyprwm/xdg-desktop-portal-hyprland **#268** (merged 2026-07-14) | `InputCapture` portal → makes the **server** side work on Hyprland | Already validated empirically on this box (xdp-hyprland 1.4.1) |
| hyprwm/... **#308** (open draft since 2024-12) | `org.freedesktop.impl.portal.RemoteDesktop` impl via libeis + wlr-virtual-pointer/virtual-keyboard; includes `Eis.cpp` (EIS socket init) | Upstream route is **stalled** (needs Hyprland mainline input-capture support + rebase); do not wait — build ours |
| **gac3k/xdg-desktop-portal-hypr-remote** | Complete 3rd-party impl of the same portal (~1900 LOC C++; `portal.cpp`, `libei_handler.cpp`, `wayland_virtual_keyboard/pointer`, `.portal` + session-bus service, tests incl. `test_remote_desktop.py`, `test_virtual_input.cpp`) | **Proof of concept is complete and works**; last commit 2025-06; **no LICENSE → reference only, do not ship/copy** |
| xdg-desktop-portal docs + flatpak **PR #762** (`ConnectToEIS`) | Spec of how apps (deskflow) obtain the EIS fd; after `ConnectToEIS`, events flow directly over EIS (backend runs libeis server) | The exact protocol surface our backend must implement |
| **liboeffis** (in libei 1.6) | Client-side wrapper of RemoteDesktop+EIS | Useful for our own EIS test client (validate backend before deskflow) |

## 3. Injection & protocol references

- `zwlr_virtual_pointer_v1` + `zwp_virtual_keyboard_v1`: implemented by Hyprland (wayland.app table covers 0.52.1; verified in this box's 0.56.2 binary strings). lan-mouse uses exactly these on Hyprland **receiving** → proven working input path on Hyprland today.
- **Known caveat** (lan-mouse README, wlroots receiving side): modifier events (CTRL/SHIFT/ALT/SUPER) with sending devices that don't use the layer-shell capture backend. **Must be explicitly tested on Hyprland in P4** (spec §12 input list).
- libei absolute-position ↔ wl_output region mapping gap (libinput/libei#65): absolute pointer targeting across monitors needs explicit output mapping. MVP maps the client screen to the primary output's logical coordinates; multi-monitor clients are a documented follow-up.
- Rust crate stack verified available: **`reis 0.7.1`** (pure-Rust libei/libeis → our portal backend can be C-free; fallback: FFI to libeis 1.6), `wayland-client 0.31`, `wayland-protocols-wlr 0.3` (virtual-pointer bindings), `wayland-protocols` (virtual-keyboard XML → `wayland-scanner` codegen, as hypr-remote/hyprwm do), `tokio`/`rustls` for the daemon transport.
- deskflow key-state nuance: EiScreen uses EIS keymaps/devices; our backend must implement EIS keyboard events (keymap from compositor), modifier/update events and the `EI_EVENT_DEVICE_START/RESUME` lifecycle (deskflow client waits for `EISessionClosed`/reconnect handling — see research §3.1).

## 4. What we borrow (concepts only; all our code stays original)

1. **Adapter stratification** (from lan-mouse + our own DeskflowManager): one `input-emulation`-style boundary per engine (deskflow), backends interchangeable.
2. **Portal backend anatomy** (from hypr-remote + hyprwm#308): `.portal` file in user XDG dir, session-bus service, per-session libeis(EIS) server, bridge to wlr-virtual-pointer/keyboard on the Hyprland socket; implement `CreateSession/SelectDevices/Start/ConnectToEIS` + devices-change signals per xdg-desktop-portal docs.
3. **Modular Rust workspace** (lan-mouse-inspired): `core` (daemon/config/trust), `deskflow-adapter`, `portal-backend`, `cli`, `gui` (GTK4). Transport = rustls over TCP on LAN (simpler than lan-mouse's webrtc-dtls; no NAT/Internet need).
4. **Discovery**: DNS-SD announce + browse with TXT metadata (avahi, already active/present on Omarchy) — goes beyond lan-mouse's hostname-only resolution; TXT carries `ver/role/name/id/ports`.
5. **Test harness pattern** (hypr-remote's `test_virtual_input.cpp` → our Rust equivalent): a tiny Wayland client that grabs keyboard+focused surface and echoes key/modifier events into a log — an automated oracle for injection, alongside `hyprctl cursorpos` for pointer.
6. **Lifecycle/supervision + doctor** are our own (nothing comparable exists for deskflow orchestration on Hyprland).

## 5. Deliberately NOT adopted

- **No GPL code vendored** (lan-mouse GPL-3) and **no unlicensed code** (hypr-remote): READMEs/glances only; independent implementation keeps the project MIT-clean (deskflow stays a runtime dependency, not embedded).
- **No webrtc-dtls P2P**: LAN-only, no Internet, simpler TLS over TCP is correct here.
- **No workspace-switch KVM gimmick** (hyprKVM): our model is barrier-crossing (deskflow semantics).
- **No SSH-transport** (waymon): deskflow already provides TLS+trust; our control plane adds explicit pairing.

## 6. Consequences for PLAN

- P4 spike unchanged in goal; upgraded in tooling: pure-Rust EIS stack (`reis` or libeis FFI) + `wayland-protocols-wlr` + a `reis`/`liboeffis`-based **EIS test client** to validate the backend without deskflow first; then validate with real `deskflow-core client`.
- Risk table gains: **modifier-key handling on Hyprland receiving** (mirrors lan-mouse caveat) and **absolute-coordinate/output mapping** — both must show in the P4/P5 test matrix (spec §12).
- If `reis` proves immature, fallback is libeis FFI (1.6 present) — decision recorded at spike start.