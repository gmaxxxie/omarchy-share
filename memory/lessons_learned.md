# Lessons Learned

## 2026-08-30 - Approve dropped the peer engine fingerprint (deskflow TLS seed never ran)

Type: lesson

Summary:
Server-side deskflow TLS failed (`fingerprint does not match trusted fingerprint`)
because PairingStore::approve() removed the pending entry before handle_pair_approve
read pending_engine_fp, so trusted-clients was never seeded. Fixed by returning the
engine fp from approve(); regression test added.

Details:
- control.rs `approve()` did `self.pending.remove(pair_id)` first; the caller then
  read `pending_engine_fp(pair_id)` which was already gone -> seed skipped silently
  (only a debug line). Client kept connecting and being rejected by deskflow
  (checkPeerFingerprints). Symptoms: server journal "fingerprint does not match
  trusted fingerprint" every ~3s; `trusted-clients` file absent; client engine logs
  "failed to connect to server: Timed out" despite control channel + clipboard OK.
- hello() already carries engine_fp (`v2:sha256:<DER sha256>`); the seed format is
  deskflow's `v2:sha256:...` (NOT the classic colons form). Certs: server
  self-generates deskflow.pem; client gets one via ensure_deskflow_cert at first
  engine spawn — pair BEFORE the client engine ever ran, and the hello carries no
  engine fp: re-pair after the client engine is up.
- Trusted re-connect does NOT re-seed (HelloDecision::Trusted path sends Welcome);
  only the approve path seeds. If trust already exists, remove+both sides + re-pair.
- `pair list` "trusted_count" reads the in-memory server_trusted (desyncs from
  config after `devices remove`); restart the daemon to resync before re-pairing.

Evidence:
Live 2-machine pairing 2026-08-30: control channel + clipboard OK, deskflow ESTAB
only after the fix; `v2:sha256:9562...` seeded into trusted-clients then session up.

Action:
If engine rejects with fingerprint warnings after a successful approve: check
~/.config/omarchy-share/deskflow/tls/trusted-clients exists; if not, this bug class
— capture fading data before consuming it, add regression tests for it.

Status: active

---

## 2026-08-29 - Bar widget load failure: missing Quickshell.Io import + stale qmlcache

Type: lesson

Summary:

Details:
- `io.omarchy.share` BarWidget.qml only imported QtQuick/Quickshell/qs.Ui, so `StdioCollector`/`Process` were unresolved → journal WARN "Plugin widget io.omarchy.share failed: ... StdioCollector is not a type" and no icon rendered. Every stock widget that polls a Process imports `Quickshell.Io` (SystemUpdate.qml, KeyboardLayout.qml).
- The shell's plugin watcher reload (`DEBUG qml: Local plugin changed, reloading`) reused the stale compiled unit (still reporting the OLD line number), so a `omarchy-shell shell rescanPlugins` was not enough. Fix = `rm -f ~/.cache/quickshell/qmlcache/*.qmlc` + `omarchy restart shell`.
- Bar icons are monochrome PUA glyphs from the icon font (menu `\ue900`, update `\uf021`; Nerd Font + Font Awesome 7 Solid installed); the share widget's emoji `\u{1F5AE}` was replaced with `\uf11c` (fa-keyboard) to match. Widget status parsing must match CLI output exactly: lines `Status: running`, `Role: <x>`, `Engine: <running|stopped>`.

Evidence:
journalctl -t omarchy-shell; extensions/omarchy-share-bar/BarWidget.qml diff; fc-list/fontTools glyph checks.

Action:
For any bar plugin, import `Quickshell.Io` when using Process/StdioCollector; after QML edits that "don't apply", clear the qmlcache and restart the shell; validate via journal WARNs before/after.

Status: active