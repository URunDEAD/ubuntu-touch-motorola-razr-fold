# Installing

> [!CAUTION]
> Installing erases the phone. The files here are test versions. Do not install them on a phone you depend on.

## Before you start

- A Motorola Razr Fold (XT2651-1) with Android build `W3WB36.36-123-2` and an
  [unlocked bootloader](https://en-us.support.motorola.com/app/standalone/bootloader/unlock-your-device-a).
- A Linux computer with `fastboot`, `python3`, `netcat-openbsd` and `iproute2`, and a USB cable straight to the phone.
- A charged battery.

Good to know:

- After installing, the phone needs the computer for every start, until you do the step "Start without the computer". Switched on
  without it, it tries to start Android. Do not accept the factory reset that Android may offer, because it erases Ubuntu Touch.
- Data on the phone is not encrypted.
- Only the partition `userdata` is written, and `boot` if you do that step. The rest of Motorola's software stays in place. Going back to Android through a factory reset is
  expected to work and has not been tried.

## Install

1. Download `installer.tar.gz`, `userdata.img.lz4` and `SHA256SUMS` from the
   [releases](https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold/releases) into one folder and unpack the installer:

   ```bash
   tar -xf installer.tar.gz
   ```

2. Switch the phone off, then hold volume down and the power key until the bootloader appears. Connect it to the computer.
3. Install:

   ```bash
   razr-fold-ubuntu-touch/install userdata.img.lz4
   ```

4. When the phone is back in the bootloader, start Ubuntu Touch:

   ```bash
   razr-fold-ubuntu-touch/start
   ```

A restart from within Ubuntu Touch ends in the bootloader. Run `start` again.

## Start without the computer

Do this once Ubuntu Touch has started well with `start`. With the phone in the bootloader:

```bash
razr-fold-ubuntu-touch/start-by-itself
```

It replaces the phone's start file in the partition `boot`. The installer has saved the original in `razr-fold-ubuntu-touch/original`.
Keep that folder. This puts the original back:

```bash
razr-fold-ubuntu-touch/start-by-itself --undo
```

If the phone does not start or hangs, hold volume down and the power key together. Count slowly to nine, or until the screen goes dark. Then let go
of the power key only, and keep volume down until the bootloader appears. Do not hold the power key longer than 15 seconds: the clock would lose its time.

**The first starts count.** After this step the bootloader allows seven starts. When the interface has run for five minutes, the start after that
lifts the limit. So let the phone run for a while at first, and restart it once. This shows the state, in the phone's Terminal app:

```bash
sudo /usr/libexec/blanc/blanc-boot slot
```

Phones that start by themselves with a file from an older installer need this step again with the new one.

If the phone stops in the bootloader because no start was left, run `start-by-itself` again. That this gives new starts was read in the
bootloader's code. Nobody has tried it. [More about this](slots.md).

The step refuses phones that run slot a, or whose slot a could still be started, because the limit could not be lifted there. Use `start` on those.

## Access from the computer

No login key is included. To use SSH over USB, copy your public key to the phone's Documents folder, for example as `key.pub`, and run
this in the phone's Terminal app:

```bash
mkdir -p ~/.ssh && cp ~/Documents/key.pub ~/.ssh/authorized_keys && sudo systemctl start blanc-ssh
```

Then connect from the computer:

```bash
ssh -p 8022 phablet@10.15.19.82
```

## Update

Needs SSH. Download `ubuntu.img.zst` of the new version and unpack it with `unzstd ubuntu.img.zst`. Then, with the phone running (it asks for the phone's passcode):

```bash
razr-fold-ubuntu-touch/tools/update-ubuntu ubuntu.img
```

Apps, files and settings stay. Restart the phone and run the `start` of the new installer, or its `start-by-itself` if the phone starts without the
computer (it needs the folder `original` of the old installer beside it). The first start after an update from an older version takes a little longer, because Android's data moves into a file of its own.
