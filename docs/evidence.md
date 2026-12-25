# Evidence

What was measured, how often, and where a test stops short. All of it comes from one phone (XT2651-1), 2026-12-24 and 2026-12-25.
What each feature can and cannot do is in [features.md](features.md).

## Tried by hand on the phone

Bluetooth, Wi-Fi, the camera app, folding, unfolding and rotation work.
Fingerprint, pen and a monitor on a USB-C dock did not. Changes for all three are built since then and still have to be tried.

## Measured on the phone over a cable

Fingers, folds and key presses were simulated here.

| What | Result |
|---|---|
| Folding and unfolding | 50 of 50 started from memory, 10 of 10 on the installed system; an open app survives |
| Sleep while folded | 2 of 2 |
| Sleep and waking by the clock | 5 of 5, started by hand |
| Frame rate | 120 frames per second; an animation of 2000 ms takes 2000 ms, also after sleep |
| Hardware video playback | 25 of 25 runs, and 20 of 20 with a broken plugin list that used to stop it |
| File transfer over USB | 200 MB each way without a difference, about 20 MB/s |
| Files while the phone is locked | Old version gave out 5 names to a client that asks directly, the patched one none |
| GPS | Position after about 10 s, accurate to 4 m |
| ADB switched on | 8 of 8 starts with USB and ADB there |
| Sensor drivers at start | 25 starts in a row without the rare fault described in [rootfs.md](rootfs.md) |
| Reset to factory defaults | A test file, the machine id and the SSH host keys were gone afterwards, the system started |
| Installing | What was read back from the phone's storage has the same SHA-256 as the image |
| Health check (`tools/health`) | 9 of 9 on the installed system |

## Checked on a computer

These run again for every change that goes to `main`, see [the results on GitHub](https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold/actions).

| What | Result |
|---|---|
| Rust helpers | 38 unit tests |
| Two displays, monitor and pen pressure, simulated | All pass (`rootfs/panel-switch/tests/run`) |
| Plugging a monitor in and out while drawing | No memory error found by AddressSanitizer (`rootfs/patches/tests/run`). ThreadSanitizer is clean too, that run is started by hand |
| Patched packages and system image | Built from pinned sources, then `rootfs/check-rootfs` |
| Kernel against the phone's stock drivers | 0 checksum mismatches, see [linux-motorola-razr-fold](https://github.com/URunDEAD/linux-motorola-razr-fold) |
