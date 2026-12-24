# Ubuntu Touch on the Motorola Razr Fold (blanc)

Work in progress. **Nothing here boots Ubuntu Touch yet.** Do not flash anything from this repository.

| Area | State |
|---|---|
| Bootloader unlock | Done with Motorola's official code |
| Device facts | Recorded in [docs/device.md](docs/device.md) |
| Feature goals | [docs/features.md](docs/features.md) |
| Safety rules and guarded tooling | [docs/safety.md](docs/safety.md), `tools/pfastboot` |
| Stock restore path | Not verified yet |
| Porting plan | [docs/plan.md](docs/plan.md) |
| Kernel | Unmodified build matches all 765 stock driver files; Ubuntu Touch build in progress |
| Root filesystem | Assembled, untested: [docs/rootfs.md](docs/rootfs.md) |
| Starting an image from memory | Works |
| First RAM-booted image | Not started |

This is an independent project, not affiliated with Motorola, UBports or Canonical.

## Tools

- `tools/pfastboot`: guarded `fastboot`, read-only plus RAM boot. Test with `tools/test-pfastboot`.
- `tools/build-baseline-kernel`: builds the phone's exact kernel commit, unmodified.
- `tools/kmicheck` (Rust): checks that prebuilt vendor modules will load on a rebuilt kernel.
