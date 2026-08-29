# Troubleshooting

## First stop

```bash
omarchy-share doctor
omarchy-share status
omarchy-share logs            # daemon + engine log (journalctl under systemd)
```

`doctor` explains most problems in plain language. Re-run it on both machines.

## Common issues

### Machine B can't discover Machine A

- Is avahi running? `systemctl is-active avahi-daemon` (needs to be active).
- Are both daemons up? `omarchy-share status` must say `Status: running`.
- Firewall: mDNS may be filtered by custom ufw configs (Omarchy allows
  multicast by default). Check `omarchy-share doctor`.

### Pairing request never arrives

- The request appears on the **server** machine:
  `omarchy-share pair list`.
- Requests expire after 2 minutes — re-run `pair connect` if it vanished.
- Both sides must be on the same L2 LAN (no client isolation in the router/AP).

### Engine keeps failing on the client

- The client needs the portal backend: `omarchy-share doctor` reports
  `portal-remote-desktop`. It's installed by `install.sh`; if it shows the
  backend file missing, run `omarchy-share-portal --install` and
  `systemctl --user restart xdg-desktop-portal`.
- If the engine complains about certificates: pairing now pre-seeds deskflow's
  trust DBs; a machine whose deskflow identity changed (config wiped) must be
  re-paired (remove the device on the server and pair again).

### Deskflow engine exits right after a Hyprland restart

The engine supervises itself; check `omarchy-share status` — it should recover
within seconds. If it loops, read the deskflow lines in `omarchy-share logs`.

### Clipboard not syncing

- `omarchy-share status` → Clipboard shows enabled? If not:
  `omarchy-share set-clipboard true`.
- `wl-copy`/`wl-paste` must be installed.
- Clipboard crosses only between **paired** machines, over the TLS control
  channel. Text only; images are not synced (by design, MVP).

### IP changed / Wi-Fi ↔ Ethernet switch

The daemon watches the LAN address and reconfigures the engine automatically
(within ~15 s). Trusted devices are keyed by identity, not IP, so pairing
survives. If you changed subnets/interface, re-run `omarchy-share doctor`.

### After suspend/resume input doesn't resume

The daemon listens for `PrepareForSleep` and restarts the engine on resume
(needs `dbus-monitor`, present by default). Wait a few seconds; if still
stuck: `omarchy-share restart`.

### Ports

| Port | Protocol | Purpose |
|---|---|---|
| 5353/udp | mDNS | discovery (multicast, usually already allowed) |
| 24800/tcp | deskflow | keyboard/mouse engine |
| 24881/tcp | TLS | pairing + clipboard control channel |

Open for the LAN only (`omarchy-share firewall allow-lan --apply`), never
`0.0.0.0` broadly.

## Logs

- Daemon/engine: `omarchy-share logs` (journalctl --user -u omarchy-share)
- Portal backend (client): `journalctl --user -u omarchy-share` (it runs as a
  daemon child)
- Shell/bar: `journalctl --user -u omarchy-shell`

Clipboard/keyboard contents are never logged anywhere.