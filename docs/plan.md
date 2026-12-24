# Porting plan

**Route:** Halium 16 with Ubuntu Touch 24.04-2.x, the phone's stock Android 16 vendor, and a rebuilt kernel.
Stock `vendor_boot`, `dtbo`, `vendor` and the vendor modules stay as shipped.

## Kernel rules

- Base: the exact commit the phone runs, `1d46253471ddbacbadc2509b59177d377aa9ff30` (6.12.38, android16-6.12, KMI generation 5).
- UBports' `android16-6.12-halium` branch is KMI generation 6. Take its commits, not the branch.
- Every import of every stock module must resolve with a matching CRC before any kernel is booted.
- Turn on: SYSVIPC (UBports' out-of-struct version), PID_NS, USER_NS, DEVTMPFS, FHANDLE, POSIX_MQUEUE, VT, SQUASHFS,
  TMPFS ACLs, AppArmor. FHANDLE is missing from UBports' fragment and systemd needs it.
- Leave CGROUP_DEVICE and CGROUP_PIDS off: they resize shared kernel structures.

## Milestones

Each needs its check to pass before the next one starts.

Done: 0a (package 80-3 only; the phone has since updated to 123-2), 0b, 0c, 1a, 1b, 2, 3. Steps 5, 6 and 7 were done **from memory**, ahead of
step 4, so no data had to be wiped. Step 8 is in progress. The installed layout was tried from memory
with a second start. Step 4 is open and needs the owner's approval; every partition except `userdata` is backed up.

| # | Step | Passes when | Writes to the phone |
|---|---|---|---|
| 0a | Hold verified stock images for the build that is installed | Digests equal the phone's `ro.boot.vbmeta.*` values | no |
| 0b | Build the unmodified kernel commit | 0 CRC mismatches against all stock modules | no |
| 0c | Add Halium commits and options | 0 mismatches, 0 missing symbols | no |
| 1a | RAM-boot the stock kernel with a command-line marker | Android starts and shows the marker | no images; slot flags may change |
| 1b | RAM-boot our kernel, `lsm=` with selinux before apparmor | Android starts with the same modules and services | as 1a |
| 2 | RAM-boot with an initramfs embedded in the kernel, nothing mounted | Shell over USB, stable for 10 minutes | as 1a |
| 3 | Inspect hardware from that shell | Storage and both panels visible, read-only | as 1a |
| 4 | First install (**wipes user data; needs the owner's explicit approval**) | systemd up, SSH over USB | yes |
| 5 | Android container | HAL list matches stock; Motorola touch service runs | yes |
| 6 | Graphics on the inner display | Test compositor draws without crashing | yes |
| 7 | Lomiri on one display with touch | Setup wizard usable | yes |
| 8 | Checklist in features.md | Three cold boots per feature | yes |
| 9 | Fold switching, pen, extras | 50 fold cycles | yes |
| 10 | Recovery, updates, release | Clean install from public instructions | yes |

## Known traps

- `fastboot boot` probably takes the ramdisk from the flashed `init_boot`, not from the image sent. Hence the embedded initramfs.
- Recovery likely shares `boot`'s kernel and `init_boot`'s ramdisk, so a bad pair could break recovery too.
- There is no usable fallback slot.
- Record `getvar all` before and after every RAM boot.
