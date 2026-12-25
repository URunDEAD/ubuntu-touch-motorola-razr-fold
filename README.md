# Ubuntu Touch on the Motorola Razr Fold (blanc)

Work in progress. Ubuntu Touch 24.04-2.x runs on this phone, from memory or installed on the `userdata` partition. The installed system still
needs a computer to start it, because `boot` is left stock. There is no ready-made image yet. **Do not flash anything from this repository**
unless you accept losing all data on the phone: the way back to Android has not been tried.

| Area | State |
|---|---|
| Works so far | Interface, photos and videos, sound, GPS, brightness, keys, sleep by hand, file transfer, display change on a simulated fold. Full list with limits: [docs/features.md](docs/features.md) |
| Needs a person at the phone | Real touch, fingerprint, vibration, loudspeaker, a real fold |
| Needs a SIM or a network | Calls, SMS, mobile data, Wi-Fi connection |
| Not started | Starting without a computer |
| Kernel | Stock commit with Halium's changes; all but one of 765 stock driver files load on it |
| Root filesystem | [docs/rootfs.md](docs/rootfs.md) |
| Restoring stock | Not tried yet |
| Plan, device facts, safety | [docs/plan.md](docs/plan.md), [docs/device.md](docs/device.md), [docs/safety.md](docs/safety.md) |

This is an independent project, not affiliated with Motorola, UBports or Canonical.

## Tools

- `tools/pfastboot`: guarded `fastboot`, read-only plus RAM boot. Test with `tools/test-pfastboot`.
- `tools/build-baseline-kernel`: builds the phone's exact kernel commit, unmodified.
- `tools/kmicheck` (Rust): checks that prebuilt vendor modules will load on a rebuilt kernel.
- `tools/ram-boot-ubuntu`: starts the kernel and the root image from memory, or the installed system (`DISK=1`).
- `tools/update-ubuntu`: replaces the system image of an installed phone and keeps the user's data.
- `tools/install-ubuntu`: writes `userdata`. **Erases all user data.**
