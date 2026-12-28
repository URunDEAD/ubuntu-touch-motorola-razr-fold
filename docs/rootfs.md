# Root filesystem

Everything above the kernel. The system can run from memory (route A) or installed on `userdata` (route B).

## Pieces

| Piece | Where it comes from |
|---|---|
| Ubuntu Touch root filesystem | UBports `24.04-2.x` arm64, build 205 (2026-12-23) |
| Halium 16 system image | UBports `halium-16.0` generic arm64, build 173 (2026-12-19), stored inside the root filesystem as `/var/lib/lxc/android/android-rootfs.img` |
| libhybris | Already in build 205: `0.1.0+git20260624+7079712`, with the Android 16 work. No extra build needed |
| Sound modules, libgbinder | Two newer UBports packages that speak the AIDL sound HAL |
| `vndservicemanager` | UBports' build. The stock one aborts when SELinux is off |
| Phone-specific files | [`overlay/system`](../overlay/system), copied to `/` |
| `blanc-boot` | [Rust helper](../rootfs/blanc-boot): write guard, Android mounts, USB network, first clock offset |
| `panel-switch` | [Rust library](../rootfs/panel-switch): switches the cover display off at start, then tells the compositor which display to use when the phone is folded |
| `absent-services` | [Rust program](../rootfs/absent-services): answers for Android services the drivers wait for |
| `shared-secret` | [Rust program](../rootfs/shared-secret): makes the key that the fingerprint reader needs, once per start |
| `display-rate` | [Rust program](../rootfs/display-rate): sets the inner display to 120 Hz before the compositor starts |
| `input` | [Rust program](../rootfs/input): passes the pens of both displays on as touch, and a double tap as the wake-up key |
| `gestures` | [Rust program](../rootfs/gestures): two chops switch the torch, and the phone is silent while it lies on its face. Both can be switched on in the settings |
| `slot` | [Rust program](../rootfs/slot): marks slot b as successfully started, see [slots.md](slots.md) |
| `reverse-charge` | [Rust program](../rootfs/reverse-charge): charges other devices on the back of the phone while the switch on the battery page is on |
| `connectivity-native` | [Rust library](../rootfs/connectivity-native): stand-in the modem's network daemon is linked against |
| Patched packages | [`rootfs/patches`](../rootfs/patches/README.md): camera, sound and frame rate fixes, passed in as `LOCAL_DEBS` |
| Vendor, odm, module partitions | The phone's own stock partitions, mounted read-only. Not in the image and not in this repository |

Exact addresses and SHA-256 sums are in [`rootfs/sources.txt`](../rootfs/sources.txt). For the first two, the MD5 also matches the
fingerprint UBports' build server publishes. That server deletes old builds, so keep the downloads.

## Build and check

```
SSH_PUBKEY=~/.ssh/id_ed25519.pub rootfs/build-rootfs /path/work /path/out
rootfs/check-rootfs /path/out/ubuntu.img
```

The build needs no root rights and never contacts a phone. The check uses `sudo` only to loop-mount the image read-only.
Needed: `cargo` with the `aarch64-unknown-linux-musl` target, `rust-lld`, `fakeroot`, `e2fsprogs`, `dpkg-deb`, `curl`, `xz`, `python3`.

## Stages

The image starts only as much as `STAGE` allows. A held stage can be released over SSH without a new image:

| Stage | Starts | Release later with |
|---|---|---|
| `storage` (default) | systemd, write guard, read-only Android mounts, USB network, SSH | |
| `container` | also the Android container and the services that need it | `sudo touch /userdata/.blanc-container`, then reboot |
| `ui` | also the display and Lomiri | `sudo touch /userdata/.blanc-ui`, then reboot |

`/userdata/.blanc-usb-moded` hands USB to Ubuntu Touch's usual `usb-moded`. Do that last: usb-moded needs the audio DSP to detect a cable.

## Access over USB

- The phone is `10.15.19.82`, SSH port `8022`, user `phablet`. The computer gets an address by DHCP.
- `ssh -p 8022 phablet@10.15.19.82`. It takes the key given at build time (its comment is removed) and the keys in
  `~/.ssh/authorized_keys`. Images built with `SSH_PUBKEY=none`, such as the released ones, have no key of their own.
- No password is set or published. Ubuntu Touch ships `phablet` with an *empty* password and a rescue SSH service that accepts it.
  Both SSH services here refuse passwords. The empty password still works for `sudo` and on the phone itself until the setup wizard sets one.
- A USB serial port (`/dev/ttyACM*` on the computer) prints the journal. It takes no input. Treat captured logs as private. Images without a login key keep it off
  until `/userdata/.blanc-serial-log` exists.
- **ADB** is off. `sudo touch /userdata/.blanc-adb` and a restart add Ubuntu Touch's own `adbd` to the port (tested: copying, access control, crashes of `adbd`, starts).
  usb-moded's `adbd-prepare.service` is off: it mounts the function named `adb`, which belongs to the Android container's own gadget.
- **File transfer (MTP)** runs next to the network. Ubuntu Touch's `mtp-server` needs a kernel function that this kernel lacks, so
  `blanc-mtp.service` runs [uMTP-Responder](https://github.com/viveris/uMTP-Responder) and adds it to the port. The computer sees the home folder
  without hidden files, and only while the screen is unlocked. If the responder ends, the network stays and the service adds it again.
  It needs [our patch](../rootfs/patches/umtp-responder-locked-storage.patch): the original only hides a locked folder from the list and still hands out
  its files on request, and it crashes when the phone is unlocked while no computer has a session open. Tested on the locked phone: the original gives out
  files, the patched one answers "store not available".
- The kernel refuses the whole USB port when one of these functions is not ready. `blanc-boot` then starts it again with the network alone.
  The kernel also turns the whole port off when a program such as `adbd` reopens its files while the port is on (`ffs_closed` in `f_fs.c`).
  `blanc-boot` waits for the programs before it switches, and `blanc-usb-watch.service` turns the port on again whenever it is off, and adds functions
  again that were left out. Before that, one start with ADB on lost USB until the next restart, because MTP and ADB joined the port 0.1 s apart.
- **Internet for the computer** is off. `sudo touch /userdata/.blanc-share` and `sudo systemctl restart blanc-dhcp blanc-share` switch it on; removing the
  file and the same command switch it off. The phone then is the computer's way to the internet and answers its name lookups, and nobody outside
  reaches the computer. Tested with a simulated network behind the phone (300 MB at 46 MB/s), not yet with Wi-Fi or a SIM.
- Settings' USB options need `usb-moded` and do not work.

## Releases

`initramfs/build-initramfs` and `linux/tools/build-kernel` make the kernel, `rootfs/build-rootfs` with `SSH_PUBKEY=none MAKE_USERDATA=1` the image, and
`tools/make-release` the files people download, with the installer from [`release/`](../release). The Image workflow does all of it.
The Release workflow publishes such a build. It is started by hand, with the checksum of the file that ran on a phone.

## How the image reaches the phone

`tools/make-boot` builds a file for the `boot` partition, for a start without a computer.

**Route A, memory only (works: `tools/ram-boot-ubuntu`).** The initramfs opens the USB network, receives `ubuntu.img` into a tmpfs (about 3.3 GiB of real data,
the file is sparse), and uses a second tmpfs as `/userdata`. Nothing on flash is written, and a power cycle returns to Android.
`blanc-boot` notices that `/userdata` is not on flash and write-protects every disk. Nothing survives a restart, so build the image with the wanted
`STAGE` instead of using the marker files.

**Route B, on userdata.** `MAKE_USERDATA=1` also makes `userdata.img`, an 8 GiB ext4 filesystem that contains `ubuntu.img`. Writing it
**destroys all user data** and needs the owner's explicit approval. The kernel is started with `blanc.disk=<stage>`: the initramfs looks for our image
on `userdata` read-only, and unlocks that partition (and its disk's own flag) only if it is there. All other partitions stay write-protected, and the
modem's and Motorola's settings partitions are still copies in memory. The root filesystem is read-only; `/home`, settings and the Android container's
data are kept on `userdata`.

- *Step 1, `userdata` only (**installed on 2026-12-25**):* `ERASE_USER_DATA=yes tools/install-ubuntu <build dir> <log dir>` brings the image into the
  phone's memory, checks it there, unlocks `userdata` and its disk only, writes, locks them again, and compares what it reads back from flash.
  `DISK=1 tools/ram-boot-ubuntu <build dir> ui <log dir>` starts it. `boot` stays stock, so a restart without the computer tries to
  start Android, which cannot use the partition and is expected to offer a factory reset. That reset erases Ubuntu Touch and is expected
  to be the whole way back to Android; neither has been tried.
  At the first start, `blanc-grow.service` makes the whole partition available.
- Failed starts go to the bootloader, not to a plain restart, because Android is no longer there to come back to. `EXTRA_CMDLINE=blanc.failsafe`
  also restarts an installed system into the bootloader after 20 minutes unless `/run/blanc-keep` exists. A kernel panic still restarts normally.
- **Restarts while `boot` is stock:** right before a restart, `/usr/lib/systemd/system-shutdown/blanc` looks at the running slot's `boot`. If it does not
  start Ubuntu Touch, a plain restart and one into the recovery go to the bootloader, so neither Android nor its recovery gets to offer a reset.
  Forced restarts (`reboot -f`, holding the power key, a kernel panic) do not pass through it.
- **"Reset phone" in Settings:** Ubuntu Touch writes `format data` into `/cache/recovery/ubuntu_command` and would restart into its own recovery, which this
  port does not have. `blanc_system_image.py` makes that an ordinary restart, and `blanc-init` erases `user-data`, `system-data`, `android-data` and the
  switch files before it mounts anything. The root image stays. An interrupted reset is finished at the next start.
- *Step 2, also `boot`:* the phone starts Ubuntu Touch by itself. The way back then also needs the stock `boot` image. Writing `boot` limits the phone
  to seven starts until the system has marked the slot, see [slots.md](slots.md).

**Android's data.** When Android's init ends in an orderly way and cannot unmount `/data`, it orders the kernel to shut that filesystem down
(`EXT4_IOC_SHUTDOWN`). `/data` was a folder of `userdata`, so `/home` and the system image would have gone down with it: input/output errors until a restart.
Now `/data` is a filesystem of its own, in the file `android-data/blanc-data.img` on `userdata` (2 GiB, or twice the content, all of it reserved).

- `blanc-boot data` runs before Android's partitions are mounted. At the first start it copies the old files into a new image. The image gets its name when it is
  complete, and only then the old files go. After a power cut the copy starts anew or the removal goes on.
- If there is not enough space, Android sees its old data and writes to memory. The next start tries again. An image that cannot be repaired
  stays where it is, and Android starts with empty data in memory.
- Init also orders the kernel through `/proc/sysrq-trigger` to kill all processes of the phone, and later to make every filesystem read-only, when unmounting
  takes too long. `kernel.sysrq = 0` does not stop that. The container has an ordinary file in memory there.
- After init has ended, restart the phone. The container alone cannot be started again: its init gave up at once on the phone, probably because of the properties the first one had left.
- The container has a `/cache` of its own in memory. Ubuntu Touch's `/cache` stays a folder on `userdata`, where `blanc-init` finds the order to reset the phone.
- Going back to an older system image starts Android with empty data. Back on the new one, the image counts, and what the older one wrote is removed.
- Tested with `tools/test-in-vm`: move, full disk, damaged image, reset, the order itself, and power cuts. A cut there loses what the system had in memory, but not
  what the disk had only in its own cache.
- Tried on the phone: the move of 373 MB took a few seconds, fingerprint and camera kept working. A reset ordered with `system-image-cli --factory-reset` worked;
  the button in Settings gives the same order and was not tried.
- Open: Android's init has ended only in an emulated machine, with `/data` in such a file, and the rest stayed writable there. On the phone nobody has tried it.
  Whether `userdata` is unmounted cleanly before a restart could not be shown, because the kernel's messages from the first seconds are overwritten by the time one can log in.
  Both filesystems were without faults after every restart.

**Updating an installed system.** `tools/update-ubuntu <ubuntu.img>` replaces the system image over USB and keeps `/home`, settings and Android's
data. It checks the copy on the phone before using it, and keeps the previous image as `ubuntu.img.old`.

**Trial of route B.** `TRIAL=1 tools/ram-boot-ubuntu ...` sends `userdata.img` and runs it like an installed system, from memory. Files, network
profiles, host keys and the machine id survived a second start from the same filesystem.

In both routes the kernel comes from `boot`, and the initramfs probably has to be embedded in it.

### What the initramfs must do

A stock Halium initramfs is **not** suitable. Ours must:

1. Take the slot from `/proc/bootconfig`. Halium's script reads only `/proc/cmdline` and falls back to `_a`; this phone runs `_b`.
2. Not run `parse-android-dynparts`. Upstream reads table 0 of `super` only, which describes slot a. In the factory table `vendor_b` is empty,
   so slot b must be read from table 1. `blanc-boot` does this later; the initramfs does not need `super` at all.
3. Write-protect every disk before mounting anything, and run no `e2fsck -y`, `resize2fs` or `mke2fs`.
4. Load the modules in `modules.load.recovery`, in dependency order. The normal list has no USB modules, and in the `storage` stage nothing else loads them.
5. Mount `ubuntu.img` as root and the user data at `/userdata`, bind the paths in `/etc/system-image/writable-paths`,
   and provide the result as `/etc/fstab`, as Halium's `process_bind_mounts` does. Without this, much of systemd fails on the read-only root.
6. Leave `/android/vendor`, `/android/odm`, `/android/metadata` and `/android/mnt` unmounted.
7. Copy vendor_boot's `first_stage_ramdisk` to `/run/first_stage_ramdisk`, and start `/sbin/init`.

## What can write to phone storage at boot

The read-only flag set by the guard (`BLKROSET`) stops programs from writing to the device and stops read-write mounts.
It does **not** stop kernel code that submits its own writes, for example through a writable device-mapper node: kernel 6.12 only logs a warning
(`bio_check_ro` in `block/blk-core.c`). So `blanc-boot` also makes its mapper nodes read-only. Programs running as root can clear the flag.

| Path | Effect | How it is disabled |
|---|---|---|
| Halium initramfs, `mke2fs` | **Formats userdata** if its first 4096 bytes are zero. Only in the variants of UBports' `motorola-eqe` and Pixel 9 ports, not in `halium-gki` | Do not use those variants (rule 3 above) |
| Halium initramfs, first mount and `e2fsck -y` | Replays the journal and repairs userdata without asking | Rule 3 |
| Halium initramfs, `resize_userdata_if_needed` | Grows the filesystem to the partition. By reading, it does nothing for `/dev/sd*`; ports patch that | Rule 3 |
| Halium initramfs, `.writable_image`, `.writable_device_image` markers | Mounts the root filesystem or system image read-write | Do not create them. The image is briefly mounted read-write even without them |
| Halium recovery, `system-image-upgrader` | Formats and resizes the data partition | Do not install a UBports recovery |
| `mount-android-partitions`, stock fstab | Mounts `metadata`, `persist`, `prodpersist` and `logks` **read-write** | `blanc-boot` occupies those mount points first. `persist` and `prodpersist` are shown read-only with changes kept in memory; the others are empty and in memory |
| Same script | Creates `/userdata/.fscrypt` and may delete `/userdata/cache` | Accepted: only inside our own userdata |
| Android `init`, `mount_all`, formattable partitions | Stock would format userdata, metadata, logks and prodpersist if unreadable | Halium 16 replaces `mount_all` (its `init` holds the message "ignoring mount for formattable partition" and no formatting tool). The guard is a second barrier |
| Android `vold` | Contains `make_f2fs` | Halium's patch removes the encrypted-userdata path; partitions are write-protected |
| `rmt_storage` | Writes modem calibration and identity: `modemst1`, `modemst2`, `fsc` | In route A it works on copies in memory. Route B still needs a decision |
| `init.oem.hw.sh` | Writes hardware settings and counters to `hw`/`utags` through a kernel driver | In route A it works on copies in memory. `hw` is unchanged after many boots; `utags` changes between boots, and Android ran in between |
| `init.mmi.touch.sh`, `touchUpg` | Can reflash the touch controller; counts failures in the settings partition | Replaced by an empty script |
| `init.mmi.wls.sh` | Asks the wireless charging chip to update its firmware after every boot | Replaced by an empty script |
| Android `init`, reboot to recovery or bootloader | Writes a command to `misc`. `init.mmi.rc` does this if modem detection fails | Write-protected |
| Boot control HAL | Can change slot flags in the partition table | Nothing calls it. The table of the disk that holds userdata stays writable in route B |
| `blanc-slot` | Sets one flag of `boot_b` in the partition table | Meant so, once after `boot` was written, before anything is mounted: [slots.md](slots.md) |
| Secure storage (`qseecomd`, KeyMint, fingerprint) | Uses the UFS RPMB area through a separate interface | **Not blocked.** Android does the same at each boot |
| `factory-wipe.service` | Runs only if `/userdata/.factory_wipe` exists. It removes the marker and powers off; the initramfs or recovery would do the wipe | Do not create the marker |
| `userdata-SWAP.img.swap`, `zram-touch`, `fstrim.timer` | Swap file only if `/userdata/SWAP.img` exists; zram is memory; trim affects mounted, writable filesystems only | Nothing to do |

If the guard cannot protect every partition, it fails, and neither the Android mounts nor the container start. SSH still works.
To allow a partition, list its name in `/usr/share/blanc/write-allow` in the overlay. Do not do this without a backup of that partition.

**Slot flags:** the bootloader counts the starts of a slot that is not marked successful ([slots.md](slots.md)) and may then switch slots, which
[safety.md](https://github.com/URunDEAD/linux-motorola-razr-fold/blob/main/docs/safety.md) forbids. Check `slot-successful` and `slot-retry-count` with `getvar all` before and after each test.

## Display, sensors, Bluetooth, sound

- One display at a time, see [Folding](#folding). Grid unit **21** (stock density 420 / 160 x 8), about 106 x 118 units. 18 shows more, 24 is larger.
  The cover display has the same density, so 21 fits it too.
- The pens' raw devices and the helper touchpads are hidden from libinput (`71-blanc.rules`).
- Sensors and vibration wait for the vendor services `vendor.sensors-hal-multihal` and `vendor.qti.vibrator`.
- Bluetooth needs `hci_vhci.ko` from our kernel build: pass it as `HCI_VHCI=`.
- Sound: the stock HAL is AIDL only. The newer UBports modules support that, with [a fix for recording](../rootfs/patches/README.md). The HAL
  keeps the streams of a crashed sound server, so `blanc-audio-hal.path` restarts it then.

## Lessons from the first boots

- **Drivers that wait forever.** Some vendor programs wait without a limit for services of Android's system server. The GPS driver does it
  on the thread that reads the modem's answers, which looks like a dead modem. Look for `Waited one second for` in `logcat`.
- **The cover display blocks sleep.** The bootloader leaves it on, and the display driver then refuses every suspend. The composer believes it is
  off, so it has to be switched on, given one black frame, and switched off.
- **Clock.** The clock chip cannot be set; Android keeps an offset in `ats_2` on `persist`. Once the chip began at 0 again, after a restart forced with the
  keys, and the offset gave a time nine months ago. `blanc-boot clock` then goes on from the last time the system has seen. The clock is slow by the time in between until
  the phone is online. Tried on the phone with a wrong
  kept offset, not with a chip that had lost its count: 52 seconds slow. Open: after a reset there is no kept offset, and if Android's does not fit either, the clock
  shows a wrong date (15 October 2026 on the test phone) until the phone is online. The vendor's `time_daemon` sets the system clock to
  the image's build date at start, so it runs without `CAP_SYS_TIME`.
- **Brightness.** repowerd takes the first backlight it finds, which is the cover display's. Its unit sees only the inner one.
- **Order.** The location service looks for the GPS driver only once, so it starts after it.
- **Charging while switched off.** The bootloader starts the system when a cable is plugged into a phone that is off, with
  `androidboot.mode = "charger"` in `/proc/bootconfig`. UBports' generator looks for that on the kernel command line only, so the system would start while
  its Android container shows a charging screen instead of starting services. `blanc-init` (`charge.rs`) stops before that: no storage is
  mounted, the screens are switched off, the light is red, or green at 100 %. The power key held for a second restarts into Ubuntu Touch, ten seconds without
  a charger switch the phone off. Checked with unit tests only. `blanc.charger blanc.failsafe` on the command line starts the same mode for a test.
- **Fingerprint.** Storing a finger needs a proof signed by the password program in the security chip. The key for it exists only after someone
  has called `ISharedSecret`, which Android's `keystore2` does at every start. `blanc-shared-secret` does it here. The
  driver asks for the key each time it is used. A refused proof shows no error: Settings just keeps waiting for the finger.
- **External monitor.** `panel-switch` tells the cover from a monitor by its size (1080x2520) and announces a monitor to Mir as the external
  display, from a thread of its own, because the composer holds a lock while it announces. The Mir patch adds what a display that comes and goes
  needs: a lock around the list of displays, no stop when the composer refuses a picture for a pulled monitor, and a time limit
  for its last picture. The vendor's composer announces a monitor only once a new picture is drawn, and an idle shell draws none, so the
  last picture is shown again a few times after the kernel reports a change. One monitor at a time. Tests on the computer: `rootfs/panel-switch/tests/run`, and
  `rootfs/patches/tests/run`, which plugs, pulls, folds and blanks all at once under two sanitizers. That test also found a fault without
  any monitor: opening and closing the phone quickly could leave the display dark. Fixed in the patch.
- **Trying a small change.** `tools/try-files` puts single changed files over the system of the running phone until its next restart, and restarts
  the services that use them. Several tried changes then go into one full update with `tools/update-ubuntu`.
- **Logs.** `tools/phone-logs` collects what the phone wrote about fingerprint, monitor and pen. The vendor's touch driver writes the place of every touch into
  the kernel log, also while the passcode is typed. Only root may read that log, and `phone-logs` leaves those lines out. Take them out of any other copy too: `touch_health`, `Finger[`,
  `pen_action`, `ABS_MT_`.
- **Pen mode.** The touch driver looks for a pen only in this mode, and drops it when a display sleeps. That also happens on folding, while the
  screen stays on, so `blanc-input` switches it on again after the hinge moves as well. Stopping `blanc-pen.service` leaves the mode.
- **Pen pressure.** Mir asks for it through a function that only Ubuntu's old libinput had (`libinput_event_touch_get_pressure`), and else
  takes 0.8. `panel-switch`, which is preloaded anyway, brings the function: for the touchscreens `blanc-pen` and `blanc-pen1` it reads the pressure from the
  device, for fingers the value stays. The shell and the app's Qt plugin each divide by 1.28, which is evened out, so an app sees 0 to 1. A change of
  pressure without any movement is seen only at the next movement. Test on the computer: `rootfs/panel-switch/tests/run`.
- **Sleep and USB.** The charger and the USB controller keep the phone awake while a cable is attached.

## Touch needs a different program than expected

`com.motorola.hardware.display.touch-service` and `stylus-service` only *configure* touch. The program that turns raw frames into touches is
**`/vendor/bin/odm_tsc`**. It ran as `odm_tsc` and `odm_tsc1` on the phone under stock Android, on both builds.

| | `odm_tsc -d 0` (inner), `-d 1` (cover) | `touch-service`, `stylus-service` |
|---|---|---|
| Service names | `odm_tsc`, `odm_tsc1` | `vendor.mot.touch-hal`, `vendor.mot.stylus-hal` |
| Started by | `init.mmi.overlay.rc`, at the end of `on boot`; marked `disabled` otherwise | class `hal` |
| User, rights | `system`, `CAP_SYS_NICE` (real-time priority 49, CPUs 4-7) | `system`, none |
| Devices | `/dev/thp`, `/dev/thp1`, `/dev/input_agent`, `/dev/input_agent1` | `/sys/class/touchscreen/{primary,secondary}/*`, `/dev/tp_tools` |
| Kernel module | `goodix_brl_thp`, blocklisted and loaded separately by the same `.rc` file at `late-init` | same |
| Libraries | loads `/vendor/lib64/libgdix_tsc.so`, which loads `libgdix_afe`, `libgdix_tsd`, `libgdix_tsa_blanc`; otherwise only `liblog`, `libc++`, `libcutils` | `libbinder_ndk`, `libhidlbase`, `com.motorola.hardware.display.{touch,stylus}-V4-ndk.so` |
| Files | `/data/vendor/touchscreen/fw/`, copied from `/vendor/etc/thp` by `init.mmi.overlay.rc` | `/data/vendor/touchrec/` |
| Properties | `ro.vendor.touch.tsa_name` (set in the vendor's `build.prop`), `ro.build.type` | `persist.vendor.touch.hardware_fold_status` |
| SELinux | domain `odm_tsc`; types `thp_device`, `vendor_touch_data_file`. No checks in its code were found, so it should run with SELinux off | domains `hal_mottouch_default`, `hal_motstylus_default`; needs only the service manager |

All of this is in the vendor partition and its `.rc` files are left unchanged, so the container should start it. `/data` must be writable, which it is
(it lives in a file in `/userdata/android-data`). Confirmed: it runs, and the interface receives its touches.

## Likely first-boot failures, in order

Written before the first boot; kept as a checklist.

Watch USB from the computer with `sudo dmesg -w`. "Serial" is the journal on `/dev/ttyACM*`.

| # | What you see | Likely cause | Check |
|---|---|---|---|
| 1 | Android starts, or the bootloader returns | Image refused, or the flashed initramfs was used instead of ours | `getvar all` before and after; the kernel version and marker once Android is up |
| 2 | Black screen, no USB, restarts by itself | Kernel panic, or a module that does not load | Back in Android or the diagnostic image: `/sys/fs/pstore`. It may be empty |
| 3 | Black screen, no USB, stays that way | USB modules missing, or a wrong load order | Compare with the diagnostic initramfs, which uses the same modules. Hold the power key to restart |
| 4 | USB from the initramfs appears, then disappears for good | No root filesystem, or systemd stopped early | Initramfs log. Check that `/sbin/init` and `/etc/fstab` were prepared (rule 5) |
| 5 | Serial works, no network | NCM or address problem | On the computer: `ip addr`. On serial: `blanc-usb`, `blanc-dhcp` |
| 6 | Network works, SSH refused or closed | `/etc/ssh` not writable, so no host keys; or another key | Serial: `blanc-ssh`. `ssh -v` |
| 7 | SSH works, `blanc-storage` failed | Slot unknown, guard incomplete, update not merged, or mapper error | `journalctl -b -u blanc-storage`; `/run/blanc`; `cat /sys/class/block/sd*/ro` |
| 8 | Many units fail | Kernel options missing (`FHANDLE`, `DEVTMPFS`, `TMPFS_XATTR`, AppArmor) | `systemctl --failed`; `zcat /proc/config.gz` |
| 9 | Container does not start | `PID_NS` or `SYSVIPC` missing, or no binder nodes | `journalctl -b -u lxc-android-config`; `ls -l /dev/binderfs`; `lxc-start -n android -F -l DEBUG` |
| 10 | Container restarts in a loop | `vndservicemanager` or another critical service aborts; `.rc` file ignored as insecure | `sudo dmesg \| grep init:`; `getprop \| grep init.svc`; `sudo lxc-attach -n android -- /system/bin/logcat -b all -d` |
| 11 | USB drops when the container starts | The vendor side took the port, or the DSP changed its role | Serial goes silent at the same time. Check that `init.mmi.usb.rc` is replaced: `mount \| grep init.mmi.usb` |
| 12 | Phone restarts about 10 to 60 s after the container starts | Watchdog, a crashed subsystem, or a vendor reboot request | pstore; last lines on serial; look for `super_image_failure` and `sys.powerctl` |
| 13 | Screen stays black in stage `ui` | Composer or mapper not usable through libhybris | `test_hwcomposer`; `journalctl -b -u lightdm`; `/var/log/lightdm`; `getprop init.svc.vendor.qti.hardware.display.composer` |
| 14 | Picture on the wrong or on both displays | The cover panel appears as a second display | Compare `/sys/class/drm/card0-DSI-*/{status,dpms}`; display 0 of the composer is the inner panel |
| 15 | Picture, but no touch | `odm_tsc` or `goodix_brl_thp` not running | `lsmod \| grep goodix`; `getprop init.svc.odm_tsc`; `ls -l /dev/thp /dev/input_agent`; `sudo test_input` or `sudo od -tx1 /dev/input/eventN` for the `gdix_input_agent` device |
| 16 | Touch works, but apps close at once | AppArmor rules or static TLS space | `sudo dmesg \| grep DENIED`; look for "cannot allocate memory in static TLS block" |
| 17 | No sound, Bluetooth, sensors or mobile network | A service gave up before its driver was ready | `systemctl status pulseaudio --user`, `bluebinder`, `sensorfwd`, `ofono` |

## Credits

The structure follows [giuliac-ut](https://github.com/alpha-liu-01/giuliac-ut) (MIT, with GPL-3.0 parts) and UBports' `halium-gki` and
Pixel 9 (`google-zumapro`, Apache-2.0) ports, which first documented several of the workarounds used here. The files in this repository were
written for this phone; the AppArmor paths come from the Pixel 9 port.

## Orientation

The inner panel is mounted sideways: its left edge is the phone's top. Android hides this
(`ro.surface_flinger.primary_display_orientation` is 270), Ubuntu Touch shows the panel as it is, 2484x2232. Four settings follow:

- Touchscreen and pen count in the upright position. `71-blanc.rules` turns them with `LIBINPUT_CALIBRATION_MATRIX`.
- The motion sensors must match the panel: `sensord.conf.d/40-blanc.conf` turns accelerometer and magnetometer.
- The camera driver gives a generic Android only two cameras. `ro.vendor.qti.va_aosp.support=1` (in `avf_qcvm_manager.rc`), which stock Android
  sets too, brings back all seven devices: the joined rear camera (0.5x to 10x), its three lenses, and both front cameras.
- Android's camera service then still offers programs that use the old camera interface, as Ubuntu Touch does, only one out of each
  joined camera and its lenses. `build-rootfs` changes one instruction in `minimediaservice` (it checks the file before and after), and all seven are
  offered. Zoom below 1x does not exist in that interface, so the ultrawide is only reachable as camera 3.
- The camera app knows "front" and "back" only. `rootfs/patches/camera-app-lenses.patch` adds a button above the one that flips the
  camera: 1x and 0.5x at the back, 1 and 2 at the front. The telephoto needs none, camera 0 uses it when it zooms in.
- The cameras report their angle from the upright position. `avf_qcvm_manager.rc` sets `aal.camera.orientations.*`, which turns the
  viewfinder, photos and videos. Checked on photos: 90 (rear) and 270 (front) degrees when upright, as the sensors require.
  Cameras 3 to 5 have the same setting now, which was not checked on photos.
- `blanc.yaml`: upright is "inverted portrait", and an app's "portrait" is mapped to it.

A test touchscreen must use the real one's name and axes (0-35711 by 0-39743), or it does not show such an error. Holding the phone
upright can be simulated while it lies face up with the accelerometer matrix `0,0,-1,1,0,0,0,-1,0`.
Not checked: compass direction, the camera picture by eye, gyroscope (sensorfw has no setting for it).

## Folding

The picture moves to the display that can be seen, and the open apps keep running. Checked with a simulated hinge switch only: 50 cycles
from memory and 10 on the installed system without a fault, other display lit after about 0.4 s, touch, brightness, upright picture,
screen off and on, and sleep while folded.

1. `panel-switch`, loaded into the system compositor, watches the hinge switch `MotFlip_LID` and announces the cover or the inner display to Mir
   as *the* primary display. While the screen is off it waits until the screen comes on, because Mir lights a display that is announced.
   After each change it waits 1.5 s: if a second change arrives while the shell applies the first, Mir can ignore all later ones.
2. [A patch](../rootfs/patches/mir-android2-panel-switch.patch) for Mir's Android platform takes the old display out of use and rebuilds the
   drawing surface in the new size. It also accepts composer changes; before, one such request ended the display server.
   It also fixes a deadlock in that platform: a fold within a moment of the screen going on or off could freeze the display until a restart.
   Provoked on purpose it froze by the third try; with the fix, 70 of 70 went well.
3. [A patch](../rootfs/patches/qtmir-foldable-panels.patch) for qtmir resizes the shell's screen instead of replacing it. Replacing it started a
   second shell and could end the first. The code is in the package `libqt5mir1server1`, not in the plugin package.
4. The cover is mounted upright, the inner display sideways, and there is one motion sensor. `QTMIR_SENSOR_AXES=landscape` turns its readings by
   a quarter while the cover is in use. Only the upright position was checked on the cover.
5. `IgnoreLid=true` for UPower: otherwise repowerd switches the screen off when the phone is folded.
6. `blanc-input backlight` copies the brightness to the cover, and `blanc-input wake` switches the screen on when the phone is opened.
7. `blanc-cover-rate.service` sets the cover to 120 Hz. This works only after the compositor has registered with the driver.

## AI key

The key is a plain search key, which Lomiri ignores. `blanc-input search-key` sends Super + A for it, Lomiri's shortcut for the app drawer
with its search field. With the screen off, the key switches the screen on. The virtual device has too few keys to count as a keyboard, so
the on-screen keyboard still appears.

## Double tap to wake

The setting writes 49 (on) or 48 (off) to `/sys/class/touchscreen/*/gesture`: the driver reads decimal numbers, its codes are 0x31 and
0x30. With the screen off, the driver then reports a double tap as a gamepad button on the devices `double-tap` (inner) and
`s-double-tap` (cover). `blanc-input wake` turns that into the wake-up key, which can switch the screen on but not off.

The vendor's `sensors.moto.so` takes both devices exclusively, so nobody else sees the tap. `hals.conf` leaves that library out.
It also served the capacitive proximity pads, case magnet and palm detection, which Ubuntu Touch does not use. Folding comes from
`sensors.qsh.so` and is unaffected.

Input device numbers change between starts. Find devices by name.

## Known faults

**Videos stop playing (fixed).** All programs share GStreamer's cached list of plugins. A program that cannot see Android's decoders sometimes writes it
anew without them, and a media service started after that played nothing (0 of 20). `media-hub` now ignores that list: 20 of 20 with the broken one in place.

**Rare start without sensors and camera** (seen twice, in roughly 80 starts; the second time `blanc-sensors.service` repaired it by itself, 61 s after the start). The sensor part of the audio DSP does not come up:
`sscrpcd` repeats "No domains available", the camera driver waits forever for the DSP, and `MotFlip_LID` is missing. The rest works.
Restarting the camera driver did not help; restarting the phone did. The cause is unknown. Ruled out:

- Device permissions: the container has its own `/dev`, and it is right.
- `sscrpcd` starting before the DSP's channel exists: it recovers when the channel appears later.

`blanc-sensors.service` now repairs it: if the fold switch is missing 40 seconds after the start, it keeps the logs in
`/var/log/blanc-sensor-fault.log`, restarts the DSP through the vendor's switch `/sys/kernel/boot_adsp/ssr`, and then the drivers. This was
checked by stopping the drivers on purpose, and has since repaired one real fault. USB and charging are not interrupted. `tools/health` shows the state.
