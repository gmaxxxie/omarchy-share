# Security model

Omarchy Share lets paired LAN machines inject keyboard/mouse events and share
clipboard text, so we treat injection as a privileged capability.

## Threat model

An attacker on the same LAN must **not** be able to:

- gain keyboard/mouse control of any machine,
- read or write clipboard content of another machine,
- re-use a once-approved pairing after it is revoked.

## Controls

| Layer | Mechanism |
|---|---|
| Discovery | mDNS advertises the service and role, but **nothing is accepted from an unpaired peer**. Discovery exposes only name/role/address/ports. |
| Pairing | First contact produces a **pending request on the server** (`pair list`); a human must explicitly approve it (`pair approve`). The requester receives nothing until approval. |
| Trust | A pair stores the peer's identity UUID + TLS certificate fingerprint, set at approval time. Reconnects must present the **same** fingerprint or they are refused (`HelloDecision::FingerprintMismatch`). |
| Revocation | `omarchy-share devices remove <id>` deletes the trust entry; the peer is immediately unknown again. |
| Transport | Control channel: TLS (rustls) with fresh per-device self-signed certs; fingerprints pinned after first approval. Engine: deskflow TLS on by default; pairing pre-seeds deskflow's `trusted-servers`/`trusted-clients` fingerprint DBs (`v2:sha256:…`). `deskflow.check_peers` defaults to `true`. |
| Clipboard | Text clipboard sync only **between paired peers**, over the TLS channel, 512 KB cap, only when `clipboard.enabled` (default true, one toggle to disable). Loop protection prevents echo storms. Clipboard content is never logged. **Pending (unpaired) sessions never receive clipboard data.** |
| Least privilege | Every component runs as the user: daemon, engine, portal backend (user-level `.portal` file, session bus), bar widget (shell process, as the user), GTK app. No root, no setuid, no global services. |
| Exposure | Control channel binds the LAN interface IP (not 0.0.0.0) when possible; deskflow binds the same. Optional ufw rules are scoped to private LAN ranges (10/8, 172.16/12, 192.168/16). |
| Logs | Key presses and clipboard contents are never written to logs (metadata only: "engine exited", "applied N bytes from peer"). |

## Pairing trust journey

1. B browses and connects to A (TLS handshake, NoVerify at the transport
   layer only).
2. B sends a Hello with its identity + control-cert fingerprint + deskflow
   engine fingerprint.
3. A shows a pending request; the user either approves or rejects.
4. On approval both sides persist trust; deskflow trust DBs are seeded.
5. On every later connection, the fingerprint must match the stored pin.

## Operational notes

- Rotating a disk image / wiping `~/.config/omarchy-share` resets identity →
  all pairings must be re-approved (by design).
- The LAN is trusted for mDNS and reachability, but **not** for identity:
  nothing is auto-trusted.
- If you believe a pairing was compromised, revoke it on the server and
  re-pair; both sides re-verify fingerprints on the next connection.

## Out of scope (for the record)

- No Internet dependency, no cloud, no Tailscale, no third-party servers.
- No mobile/web/central-server surfaces exist at all.
- Images/files are not synced in the MVP.