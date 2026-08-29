# Omarchy Share

Share one keyboard, one mouse and a bidirectional clipboard between Omarchy
computers on the same local network — a software KVM, powered by
[Deskflow](https://deskflow.org) under an Omarchy-native control plane.

> **Status: Phase 1–2 complete (research + architecture). Implementation starts
> with P1.** See [docs/RESEARCH.md](docs/RESEARCH.md),
> [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/PLAN.md](docs/PLAN.md).

## Highlights

- **No manual configuration**: LAN discovery (Avahi), explicit pairing with
  Allow/Reject, TLS by default, discover → approve → done.
- **Server / Client roles**: the machine with the physical keyboard/mouse is
  the Server; other Omarchy machines connect as Clients.
- **Clipboard sync** that is on by default and easy to disable.
- **Doctor** command for diagnosis, clean Hyprland session integration via a
  user systemd unit, zero root, zero cloud, zero Tailscale.

## Roadmap

| Phase | State |
|---|---|
| 1 Research | ✅ [docs/RESEARCH.md](docs/RESEARCH.md) |
| 2 Architecture | ✅ [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) |
| 3–7 Implementation, hardening, UI, docs | ⬜ [docs/PLAN.md](docs/PLAN.md) |

## License

MIT (project code). Deskflow remains GPL-2.0 — this project does not modify
or embed it; it orchestrates the packaged engine.