# Feature goals

The target for this port. A feature is only marked working after a recorded test on the phone.

Status: `todo`, `partial`, `works`, `n/a` (hardware absent), `blocked` (outside this port).

State of 2026-12-24, build 123-2, Ubuntu Touch running from memory. Tests were done over USB, without a person at the phone:
touches and key presses were injected, and nobody has looked at, listened to or felt anything yet. `partial` means that the
part named in the row was measured and the rest was not.

## Part 1: Ubuntu Touch device checklist (first priority)

### Actors

| Feature | Status |
|---|---|
| Manual brightness | works (measured at the display driver) |
| Torchlight | works |
| Vibration | partial (reaches the driver; nobody has felt it) |
| Notification LED | partial (the driver accepts red, green and blue; nobody has looked for a light) |

### Camera

| Feature | Status |
|---|---|
| Flashlight | works |
| Photo | works |
| Video | works (1440x1080 with sound) |
| Switching between cameras | works |

### Cellular

| Feature | Status |
|---|---|
| Carrier info, signal strength | todo (needs a SIM; both modems are online) |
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
| Boot into UI | works |
| Hardware video playback | works (25 of 25 runs, and 20 of 20 with a broken plugin list, which used to stop playback; picture not looked at) |

### Misc

| Feature | Status |
|---|---|
| AppArmor patches | works (Halium's patches for network, socket and D-Bus rules are in the kernel, and the sandbox is active: it kept the media service from writing a crash dump) |
| Anbox patches | n/a (deprecated) |
| Battery percentage | works |
| Offline charging | partial (built, never run: charges with dark screens and a red or green light; only used once `boot` holds this port. Until then the phone's stock Android start handles it) |
| Online charging | partial (charger and level are reported; charging was not timed) |
| Wireless charging | todo |
| Recovery image | todo |
| Reset to factory defaults | works (ordered the way Settings does it, not by its button; while `boot` is stock the computer has to start the phone again) |
| SD card storage | n/a (no slot) |
| RTC time | works (first offset taken from Android) |
| Shutdown / Reboot | partial (restart works; shutdown not tested) |
| Wireless external monitor | partial (Ubuntu Touch's Miracast service is included and Android's side has the video encoder it needs; the switch in Settings was hidden and is now shown. Never tried) |
| Waydroid | todo (kernel and Waydroid 1.6.3 are ready; Waydroid's servers have no Android 16 vendor image, [another port](https://github.com/alpha-liu-01/giuliac-ut) builds 64-bit ones) |

### Network

| Feature | Status |
|---|---|
| Bluetooth | works (tried by hand; paired, music from another phone comes in and plays) |
| Flight mode | works (Wi-Fi, Bluetooth and both modems go off and come back) |
| Hotspot | partial (starts and has an address; no device has joined) |
| NFC | partial (service and chip run; no tag tested) |
| WiFi | works (connected, internet reachable; speed and range not measured) |

### Sensors

| Feature | Status |
|---|---|
| Automatic brightness | partial (dims in a dark room; more light not tested) |
| Fingerprint reader | partial (enrolling failed when tried by hand. Likely cause: nobody made the common key for the security chip's password and fingerprint programs; `blanc-shared-secret` now does, not tried yet) |
| GPS | works (position after about 10 s, accurate to 4 m; satellite data was fresh, a cold start is untested) |
| Proximity | partial (sensor delivers values; not tested in a call) |
| Rotation | works (turned by hand). After a start lying flat, the picture stays sideways until the phone is lifted |
| Touchscreen | works on the inner display (setup and apps used by hand); cover display only with injected touches |
| Double touch to wake | partial (works with a simulated double tap; not tried with a finger, or while the phone sleeps). Off by default: Settings, Gestures |

### Sound

| Feature | Status |
|---|---|
| Earphones | todo (USB-C digital or Bluetooth; no headphone jack) |
| Loudspeaker | partial (plays; nobody has listened) |
| Microphone | works (sound is in the recordings) |
| Volume control | works |
| FM radio | n/a (not supported) |

### USB

| Feature | Status |
|---|---|
| MTP access | works (200 MB copied both ways without a difference, about 20 MB/s). No access while locked, tested with a client that asks directly |
| Internet over USB for the computer | partial (works with a simulated network; off by default; not tried with Wi-Fi or a SIM) |
| ADB access | works, off by default (60 MB both ways without a difference; a computer needs permission on the phone, the dialog there is not tested) |
| Wired external monitor | partial (a monitor on a USB-C dock stayed dark, because monitors were not passed on to the display server. They are now. Plugging and pulling was stress-tested on the computer with a simulated composer, never with a monitor) |

### Not on the list, but tested

| Feature | Status |
|---|---|
| Sleep | partial (5 of 5 sleeps started by hand, woken by the clock; sleeping by itself needs the cable unplugged) |
| Power key, volume keys | works |
| Sound comes back after a crash of the sound server | works |

## Part 2: Razr Fold features (second priority)

Evidence is what stock Android exposes on the phone. It shows the hardware is there, not that Linux can use it.

| Feature | Status | Evidence on the phone |
|---|---|---|
| Inner display | works | 2232x2484, up to 120 Hz |
| Cover display | works (folded by hand). Touch, brightness and 120 Hz there were checked by simulation | 1080x2520; also has a 165 Hz mode, not used |
| Switching displays on fold and unfold | works (folded and unfolded by hand; 50 of 50 simulated cycles before) | Android device states; `MotFlip_LID` |
| Hinge angle and postures | partial (the angle is available to apps as the sensor `hingesensor` and reads 180 degrees when flat; other angles not tried, no app uses it) | `Hinge Angle` sensor |
| High and variable refresh rate | partial (both displays fixed at 120 Hz: an animation in an app draws 120 frames per second; an idle display draws only a few. The rate does not adapt; power use not measured) | 24, 30, 60, 90, 120 and 165 Hz modes listed |
| HDR | todo | HDR types reported by the display |
| Pen: position and pressure | partial (reported as not working while it was switched off; now on by default. Position works as a finger with a simulated pen, pressure was checked on the computer. Not tried with a real one. If fingers work worse since: `sudo touch /userdata/.blanc-no-pen`, then restart) | stylus input device, 4096 pressure levels |
| Pen: tilt | todo (the display server's touch events have no field for it) | stylus input device, -90 to 90 on both axes |
| Pen: hover | todo (the display server knows no pens. A hovering mouse pointer instead would switch the shell to desktop mode) | Motorola's documentation |
| Pen: button | partial (a press away from the glass takes a screenshot; unit tests only) | one button documented; the driver declares three codes |
| Pen on the cover display | partial (passed on like the inner one, unit tests only) | second stylus device; Motorola documents pen support on both displays |
| Touch strip or touchpad mode | todo | `moto_foldable_touchpad`; purpose to confirm |
| All rear and front cameras | partial | Main, ultrawide, telephoto and both front cameras take photos through Ubuntu Touch's camera interface. The camera app by itself reaches only the first camera of each side; a patch adds a button for the ultrawide and the second front camera. The patched app's files load, but the button was not tried yet. The camera app itself was tried by hand and works |
| Fingerprint reader | partial (enrolling failed when tried by hand. Likely cause: nobody made the common key for the security chip's password and fingerprint programs; `blanc-shared-secret` now does, not tried yet) | in the power key |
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
| Barometer, compass, step counter | partial (barometer and compass deliver values; the step counter is available, no steps counted yet) | sensors listed |
| Lift, flip and chop gestures | todo | Motorola sensors listed |
| Two-cell battery reporting | works (the driver reports each cell, the battery indicator shows the joined level; no app shows the cells) | `main_battery` and `flip_battery` |
| AI key | partial (opens the app drawer with its search field, or switches the screen on; checked with injected key presses) | a plain key sending `KEY_SEARCH` |
| Phone case detection | todo | `phone_case_hall_sensor` |
