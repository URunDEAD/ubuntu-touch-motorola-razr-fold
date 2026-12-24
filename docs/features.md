# Feature goals

The target for this port. A feature is only marked working after a recorded test on the phone.

Status: `todo`, `partial`, `works`, `n/a` (hardware absent), `blocked` (outside this port).

## Part 1: Ubuntu Touch device checklist (first priority)

### Actors

| Feature | Status |
|---|---|
| Manual brightness | todo |
| Torchlight | todo |
| Vibration | todo |
| Notification LED | todo (none documented; to confirm) |

### Camera

| Feature | Status |
|---|---|
| Flashlight | todo |
| Photo | todo |
| Video | todo |
| Switching between cameras | todo |

### Cellular

| Feature | Status |
|---|---|
| Carrier info, signal strength | todo |
| Data connection | todo |
| Incoming, outgoing calls | todo |
| LTE calling (VoLTE) | todo |
| MMS in, out | todo |
| PIN unlock | todo |
| SMS in, out | todo |
| Change audio routings | todo |
| Voice in calls | todo |
| Volume control in calls | todo |
| Dual SIM | todo |

### Endurance

| Feature | Status |
|---|---|
| 24+ hours battery lifetime | todo |
| 7+ days stability | todo |

### GPU

| Feature | Status |
|---|---|
| Boot into UI | todo |
| Hardware video playback | todo |

### Misc

| Feature | Status |
|---|---|
| AppArmor patches | todo |
| Anbox patches | n/a (deprecated) |
| Battery percentage | todo |
| Offline charging | todo |
| Online charging | todo |
| Wireless charging | todo |
| Recovery image | todo |
| Reset to factory defaults | todo |
| SD card storage | n/a (no slot) |
| RTC time | todo |
| Shutdown / Reboot | todo |
| Wireless external monitor | todo |
| Waydroid | todo |

### Network

| Feature | Status |
|---|---|
| Bluetooth | todo |
| Flight mode | todo |
| Hotspot | todo |
| NFC | todo |
| WiFi | todo |

### Sensors

| Feature | Status |
|---|---|
| Automatic brightness | todo |
| Fingerprint reader | todo |
| GPS | todo |
| Proximity | todo |
| Rotation | todo |
| Touchscreen | todo |
| Double touch to wake | todo |

### Sound

| Feature | Status |
|---|---|
| Earphones | todo (USB-C digital or Bluetooth; no headphone jack) |
| Loudspeaker | todo |
| Microphone | todo |
| Volume control | todo |
| FM radio | n/a (not supported) |

### USB

| Feature | Status |
|---|---|
| MTP access | todo |
| ADB access | todo |
| Wired external monitor | todo (DisplayPort over USB-C, connector `DP-1` present) |

## Part 2: Razr Fold features (second priority)

Evidence is what stock Android exposes on the phone. It shows the hardware is there, not that Linux can use it.

| Feature | Status | Evidence on the phone |
|---|---|---|
| Inner display | todo | 2232x2484; modes up to 120 Hz seen, assignment to panel to confirm |
| Cover display | todo | 1080x2520; modes up to 165 Hz seen, assignment to panel to confirm |
| Switching displays on fold and unfold | todo | Android device states; `MotFlip_LID` |
| Hinge angle and postures | todo | `Hinge Angle` sensor |
| High and variable refresh rate | todo | 24, 30, 60, 90, 120 and 165 Hz modes listed |
| HDR | todo | HDR types reported by the display |
| Pen: position and pressure | todo | stylus input device, 4096 pressure levels |
| Pen: tilt | todo | stylus input device, -90 to 90 on both axes |
| Pen: hover | todo | Motorola's documentation |
| Pen: button | todo | one button documented; the driver declares three codes |
| Pen on the cover display | todo | second stylus device; Motorola documents pen support on both displays |
| Touch strip or touchpad mode | todo | `moto_foldable_touchpad`; purpose to confirm |
| All rear and front cameras | todo | 7 camera HAL devices, some may be logical |
| Fingerprint reader | todo | `goodix_fod_mmi`; location to confirm |
| Face unlock | todo | face HAL and feature flag |
| eSIM | todo | eUICC feature flags |
| 5G | todo | to confirm |
| Satellite messaging | todo | feature flag only; may depend on carrier |
| UWB | todo | feature flag and HAL |
| NFC card emulation | todo | feature flags |
| Wi-Fi Direct, Aware and RTT | todo | feature flags |
| Reverse wireless charging | todo | Motorola power-share HAL |
| Fast wired charging | todo | 80 W per Motorola |
| Desktop mode on an external display | todo | Motorola mobile desktop package |
| Barometer, compass, step counter | todo | sensors listed |
| Lift, flip and chop gestures | todo | Motorola sensors listed |
| Two-cell battery reporting | todo | `main_battery` and `flip_battery` |
| AI key | todo | reported to be a plain key sending `KEY_SEARCH`; to confirm |
| Phone case detection | todo | `phone_case_hall_sensor` |
