# Decisions

## 2026-08-29 — Deskflow is the engine; our own RemoteDesktop portal backend for client injection

Type: decision

Summary:
Use Deskflow 1.26 (official `extra`) as the input engine; never fork it. The
one missing piece — client-side input injection on Hyprland — is provided by
our own `org.freedesktop.impl.portal.RemoteDesktop` backend (libeis + wlr
virtual pointer/keyboard), not by patching deskflow.

Details:
- Server mode on Hyprland works out of the box (verified empirically).
- Client mode requires the RemoteDesktop portal; xdg-desktop-portal-hyprland
  lacks it (PR #308 draft). Upstream status should be re-checked before
  dropping our backend (if merged, our backend becomes redundant).
- Reference implementations: hyprwm PR #308, gac3k/xdg-desktop-portal-hypr-remote
  (unlicensed — reference only). Crate stack: `reis` (pure-Rust libei/libeis)
  or libeis FFI fallback + wayland-client + wayland-protocols-wlr.

Alternatives rejected:
- Forking/patching deskflow-client (fallback only if the portal path fails).
- ydotool/uinput injection (privilege + races).
- lan-mouse as the engine (mouse-only, GPL; but its wlroots backends proved
  the injection protocols work on Hyprland).

Status: active

---

## 2026-08-29 — Config layout & generated-file isolation

Type: decision

Summary:
User config lives only in `~/.config/omarchy-share/config.toml` (0600, atomic);
all Deskflow artifacts are generated under `.../deskflow/` and are disposable.

Details:
- Role/identity/trust/topology/clipboard/ports live in config.toml only.
- Deskflow settings INI must set `server.externalConfig=true` plus
  `server.externalConfigFile` to point at our layout file (verified against
  deskflow 1.26 source: `Settings::serverConfigFile()`).
- `-s` on deskflow-core is the full settings file path.

Status: active

---

## 2026-08-29 — Role-split installs + smaller release binaries

Type: decision

Summary:
Fixed-role deployments get lighter: `install.sh --role server|client` (+ `--no-gui`),
and `[profile.release]` got `lto=thin, codegen-units=1, panic=abort, strip`
which cut the three binaries from 14.4MB to 7.6MB total.

Details:
- Analysis: runtime cost is ~equal on both roles (~17MB resident: daemon +
  avahi; client adds the EIS portal process when injecting, server adds only a
  firewall rule). The real weight is the build chain (rust toolchain + target/
  2.7G cache), so the biggest convenience win is prebuilt binaries (PKGBUILD,
  deferred) and role-trimmed installs.
- Portal backend is used only by `Role::Client` (daemon `start_portal_supervisor`
  spawns/kills it by role) — server-only installs drop it (6.3MB binary +
  .portal registration). Role change = re-run the other `--role` install.
- Server install auto-applies allow-lan firewall when passwordless sudo exists,
  else prints the one-liner; client needs outbound only.
- panic=abort is safe: no catch_unwind in crates; `cargo test` uses dev profile
  (41 tests green).

Alternatives rejected:
- Cargo feature flags to drop the portal crate at build time (saves only ~6MB
  of distribution; not worth the workspace complexity for now).

Status: active

---

## 2026-08-29 — Clipboard sync is our own channel, not deskflow's

Type: decision

Summary:
Clipboard sync is implemented in the extension (wl-copy/wl-paste over the TLS
control channel), because deskflow's Wayland clipboard needs V2 portals
(GNOME 50+/KDE 6.7.1+) unavailable on Hyprland.

Status: active