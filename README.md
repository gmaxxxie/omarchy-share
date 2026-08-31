# Omarchy Share

Share one keyboard, one mouse and a bidirectional clipboard between Omarchy
computers on the same local network — a software KVM, powered by
[Deskflow](https://deskflow.org) under an Omarchy-native control plane.

> **Status (2026-08-30): experimental · two-machine verified** — TLS control
> channel, bidirectional clipboard, and the Deskflow engine link are all up and
> validated on two real machines (server + client, `doctor` READY on both).
> **Known upstream blocker**: Deskflow fails to cross the barrier on a scaled
> Hyprland (scale 1.25 / 1.6 / 2) — upstream
> [deskflow PR #10079](https://github.com/deskflow/deskflow/pull/10079) is not
> merged; the server needs a Deskflow build carrying that patch (build /
> troubleshooting in [docs/OPERATIONS.md](docs/OPERATIONS.md)).
> **Looking for maintainers & testers** — join the
> [Discussions](https://github.com/gmaxxxie/omarchy-share/discussions) to finish
> the two-machine acceptance, packaging, and a GUI pairing dialog.

## Highlights

- **No manual configuration**: LAN discovery (Avahi), explicit pairing with
  Allow/Reject, TLS by default, discover → approve → done.
- **Server / Client roles**: the machine with the physical keyboard/mouse is
  the Server; other Omarchy machines connect as Clients.
- **Clipboard sync** that is on by default and easy to disable.
- **Doctor** command for diagnosis, clean Hyprland session integration via a
  user systemd unit, zero root, zero cloud, zero Tailscale.

| Phase | State |
|---|---|
| 1 Research | ✅ [docs/RESEARCH.md](docs/RESEARCH.md) + [docs/REFERENCES.md](docs/REFERENCES.md) |
| 2 Architecture | ✅ [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| 3 Spine (P0–P1) | ✅ config/daemon/CLI/systemd + real deskflow server orchestration |
| 4 Discovery + pairing + control channel (P2) | ✅ avahi + TLS + pairing, gate passed on loopback |
| 5 Deskflow adapter server mode (P3) | ⬜ (P1 covers the server-start path) |
| 6 Client injection spike (P4) | ✅ portal backend built, gate passed |
| 7 Client mode + topology + clipboard (P5) | ✅ clipboard both ways + client engine E2E on loopback |
| 8 Hardening + doctor polish (P6) | ✅ seeding, recovery, chaos 6/6 |
| 9 UI (GTK4) + bar widget + docs (P7) | ✅ initials: GTK app + top-bar 🖮 widget; 2-machine acceptance pending |

## Build & status

```bash
cargo build
cargo test    # 33 unit tests
# smoke: OMARCHY_SHARE_DESKFLOW_BIN=/path/to/deskflow-core-parent omarchy-share set-role server && start
# pairing (two machines / two isolated XDG dirs):
#   server: omarchy-share pair list → pair approve <pair_id>
#   client: omarchy-share browse → pair connect <name>
```

## Docs

- [Research](docs/RESEARCH.md) — feasibility evidence
- [Architecture](docs/ARCHITECTURE.md) — components/state/security/flow
- [Similar solutions](docs/REFERENCES.md) — borrow analysis
- [Plan](docs/PLAN.md) — phased roadmap with the P4 risk spike

## Known limitation

### Deskflow can't cross the barrier on scaled Hyprland (upstream, unmerged)

On Hyprland with a monitor scale of 1.25 / 1.6 / 2, Deskflow's InputCapture
barriers use **logical** pixels while the libei device shape reports
**physical** pixels, so an edge activation is immediately released and the
pointer never leaves the screen (cursor/keyboard can even get stuck in the
capture loop). Tracked upstream in
[deskflow PR #10079](https://github.com/deskflow/deskflow/pull/10079).

**Workaround (server side):** build Deskflow with PR #10079 applied and put
`deskflow-core` on the server's PATH ahead of the packaged one (see
`docs/OPERATIONS.md` → Troubleshooting). Scale 1.0 avoids the mismatch but can
trigger the stuck-capture state — not recommended.

## License

MIT (project code). Deskflow remains GPL-2.0 — this project does not modify
or embed it; it orchestrates the packaged engine.