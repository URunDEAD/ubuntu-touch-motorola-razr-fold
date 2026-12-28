<h1 align="center">Ubuntu Touch for the Motorola Razr Fold</h1>

<p align="center">Ubuntu Touch 24.04 on Motorola's foldable, with both displays, the pen and the original drivers.</p>

<p align="center">
  <a href="https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold/actions/workflows/checks.yml"><img src="https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold/actions/workflows/checks.yml/badge.svg?branch=dev" alt="Checks"></a>
  <a href="https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold/actions/workflows/image.yml"><img src="https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold/actions/workflows/image.yml/badge.svg?branch=dev" alt="Image"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-GPL--3.0-blue" alt="GPL-3.0"></a>
</p>

<p align="center"><img src="docs/images/main-screen.png" width="620" alt="Ubuntu Touch on the inner display"></p>

> [!WARNING]
> Early development. Installing erases the phone.

## Features

| ✅ Working | 🧪 Testing | ❌ Not working |
|---|---|---|
| Inner and cover display | USB-C monitor | Waydroid |
| Folding and unfolding | Wireless display | HDR |
| Touch and rotation | Calls, SMS and mobile data | Pen tilt and hover |
| 120 Hz | NFC and hotspot | Face unlock |
| Wi-Fi and Bluetooth | Sleep | eSIM |
| Fingerprint reader | | UWB |
| Pen and its button | | Desktop mode |
| Loudspeaker and vibration | | |
| Automatic brightness | | |
| Camera and video recording | | |
| Hardware video playback | | |
| GPS | | |
| File transfer over USB | | |
| Reverse wireless charging | | |

[Full list](docs/features.md)

## Device

| | |
|---|---|
| Model | Motorola Razr Fold (XT2651-1, `blanc`) |
| Processor | Qualcomm SM8845 |
| Memory and storage | 16 GB, 512 GB |
| Inner display | 2484 × 2232, 120 Hz |
| Cover display | 1080 × 2520, 120 Hz |
| Base | Halium 16, Linux 6.12.38, Android 16 vendor |

## Installing

[Installation guide](docs/install.md). The first test version is not released yet.

## Building

```bash
git clone --recurse-submodules https://github.com/URunDEAD/ubuntu-touch-motorola-razr-fold.git
```

1. Build the [kernel](https://github.com/URunDEAD/linux-motorola-razr-fold#building).
2. Build the patched packages on arm64 Ubuntu 24.04 (use a container, it changes the system):
   `rootfs/build-packages <debs>`
3. Build the image, with your public key for SSH over USB, or `SSH_PUBKEY=none`:
   `LOCAL_DEBS=<debs> SSH_PUBKEY=<key.pub> rootfs/build-rootfs <work> <out>`

[docs/rootfs.md](docs/rootfs.md) covers the image, installing and updating. Read the
[safety rules](https://github.com/URunDEAD/linux-motorola-razr-fold/blob/main/docs/safety.md) before connecting a phone.

## Contributing

Open pull requests against `dev`. `tools/check` runs the tests locally. Testers with a pen, a USB-C monitor or a SIM card are welcome.

## Credits

[UBports](https://ubports.com), [Halium](https://halium.org) and the [projects listed here](docs/references.md).

## Licence

[GPL-3.0-or-later](LICENSE). [Patches](rootfs/patches) keep the licence of the project they change.

Not affiliated with Motorola, UBports or Canonical.
