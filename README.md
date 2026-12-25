<h1 align="center">Ubuntu Touch on the Motorola Razr Fold</h1>

<p align="center">
  <a href="https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold/actions/workflows/checks.yml"><img src="https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold/actions/workflows/checks.yml/badge.svg?branch=main" alt="Checks"></a>
  <a href="https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold/actions/workflows/image.yml"><img src="https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold/actions/workflows/image.yml/badge.svg" alt="Image build"></a>
</p>

<p align="center"><b>A real Linux phone that unfolds.</b><br>
Ubuntu Touch 24.04 on the XT2651-1 (<code>blanc</code>): fold it, and the picture moves to the cover display.</p>

<p align="center">
  <a href="docs/features.md">All features</a> &nbsp;·&nbsp;
  <a href="docs/evidence.md">Evidence</a> &nbsp;·&nbsp;
  <a href="docs/rootfs.md">How it works</a> &nbsp;·&nbsp;
  <a href="docs/plan.md">Plan</a> &nbsp;·&nbsp;
  <a href="https://github.com/URunDEAD/linux-motorola-razr-fold">Kernel and hardware</a>
</p>

> [!WARNING]
> Work in progress, for developers. There is no ready-made image, installing erases the phone, and the way back to Android has not been tried.

<p align="center">
  <img src="docs/images/inner-app-drawer.png" height="380" alt="App drawer with the keyboard on the inner display">
  <img src="docs/images/cover-welcome.png" height="380" alt="Welcome screen on the cover display">
  <img src="docs/images/cover-language.png" height="380" alt="Language choice on the cover display">
</p>
<p align="center"><sub>Screenshots from the phone, only made smaller. Left: the inner display. Middle and right: the cover display.</sub></p>

## What works

<table>
<tr>
<td width="33%" valign="top">

**Tried by hand**

✅ Folding and unfolding<br>
✅ Touch and rotation<br>
✅ Wi-Fi<br>
✅ Bluetooth music<br>
✅ Camera app

</td>
<td width="33%" valign="top">

**Measured over a cable**

✅ Hardware video playback<br>
✅ Video recording with sound<br>
✅ GPS, accurate to 4 m<br>
✅ 120 Hz on both displays<br>
✅ Brightness, torch, keys<br>
✅ File transfer over USB

</td>
<td width="33%" valign="top">

**Built, waiting for a try**

🧪 Fingerprint reader<br>
🧪 Pen on both displays<br>
🧪 Monitor over USB-C<br>
🧪 Wireless display<br>
🧪 Ultrawide camera button

</td>
</tr>
<tr>
<td valign="top">

**Needs a SIM card**

⏳ Calls and SMS<br>
⏳ Mobile data

</td>
<td valign="top">

**Not yet**

⬜ Starting without a computer<br>
⬜ Android apps (Waydroid)<br>
⬜ HDR, pen tilt and hover

</td>
<td valign="top">

**The rule**

A feature counts as working only after a recorded test on the phone.
[Every row, with its limits](docs/features.md), and [what was measured](docs/evidence.md)

</td>
</tr>
</table>

## How it fits together

```mermaid
flowchart TB
    A["<b>Ubuntu Touch 24.04</b><br>Lomiri, apps"] --> B["<b>Patched for a foldable</b><br>Mir, qtmir, sensors, sound, video"]
    B --> C["<b>Small helpers in Rust</b><br>start, displays, pen, fingerprint key"]
    C --> D["<b>Android 16 drivers, as shipped</b><br>in a Halium container"]
    D --> E["<b>Linux 6.12.38</b><br>rebuilt, still loads the stock drivers"]
```

The phone's own drivers stay untouched. What Ubuntu Touch did not know yet is how to live on two displays that take turns, and that is most of this repository.

| | |
|---|---|
| [`rootfs/`](rootfs) | Builds the system image, with the Rust helpers and the [patches to UBports packages](rootfs/patches) |
| [`overlay/`](overlay/system) | Files added to the system: services and settings |
| [`initramfs/`](initramfs/blanc-init) | The first program after the kernel, in Rust |
| [`tools/`](tools) | Install, update, start from memory, collect logs |
| [`linux/`](https://github.com/URunDEAD/linux-motorola-razr-fold) | Kernel, hardware facts and safety rules, shared with other ports |

## Build it

```bash
git clone --recurse-submodules https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold.git
```

1. **Kernel:** follow [linux/README](https://github.com/URunDEAD/linux-motorola-razr-fold#build-the-kernel).
2. **Patched packages:** `rootfs/build-packages <dir>` on a throwaway arm64 Ubuntu 24.04.
3. **System image:** `LOCAL_DEBS=<dir> SSH_PUBKEY=<your key.pub> rootfs/build-rootfs <work dir> <output dir>`
4. **Check it:** `rootfs/check-rootfs <output dir>/ubuntu.img`

GitHub does steps 2 to 4 for every change that goes to `main`. Its image is thrown away afterwards: each image carries the SSH key of the person who built it.

<details>
<summary><b>On the phone</b> (bootloader unlocked, all data on it lost)</summary>

<br>

| Tool | What it does |
|---|---|
| `tools/ram-boot-ubuntu` | Starts everything from memory and writes nothing. With `DISK=1` it starts the installed system |
| `tools/install-ubuntu` | Writes `userdata` and nothing else. **Erases all user data** |
| `tools/update-ubuntu` | Replaces the system of an installed phone, keeps the user's data |
| `tools/phone-logs` | Collects logs about fingerprint, monitor and pen |
| `tools/health` | Tells on the phone whether all drivers came up |

Read the [safety rules](https://github.com/URunDEAD/linux-motorola-razr-fold/blob/main/docs/safety.md) first.

</details>

## Contributing

Changes go to `dev`. `main` only takes merges from `dev` that passed every check. `tools/check` runs the quick ones on your computer.
Useful right now: people with this phone, a pen, a USB-C monitor or a SIM card.

Thanks to [UBports](https://ubports.com), [Halium](https://halium.org) and the [projects this learned from](docs/references.md).
Patches keep the licence of the project they change; the Rust programs are GPL-3.0-or-later.
An independent project, not affiliated with Motorola, UBports or Canonical.
