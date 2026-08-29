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

## 2026-08-29 — Clipboard sync is our own channel, not deskflow's

Type: decision

Summary:
Clipboard sync is implemented in the extension (wl-copy/wl-paste over the TLS
control channel), because deskflow's Wayland clipboard needs V2 portals
(GNOME 50+/KDE 6.7.1+) unavailable on Hyprland.

Status: active