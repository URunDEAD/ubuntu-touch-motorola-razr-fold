# Foldable and extra features: expected effort

Estimated from source code before the first boot. For what has been tested since, see [features.md](features.md).
Small is days, medium is weeks, large is months, for one person.

| Feature | Main gap | Effort |
|---|---|---|
| Touch | Closed vendor service must run in the container; **blocks everything else** | small to medium |
| Inner display only, tablet layout | Hide the cover panel at first: Mir would treat it as an external monitor | small |
| Wired and wireless charging | Mostly handled in firmware | none to small |
| Fingerprint | AIDL support exists in biometryd | small |
| Reverse charging, charge limit | Kernel controls exist, no settings UI | small |
| Dual SIM, 5G | ofono AIDL code exists | small to medium |
| eSIM | lpac needs its QRTR driver; no UI | small, UI medium |
| NFC tags | AIDL plugin exists | small |
| Hinge angle | Done as a sensor; nothing in Ubuntu Touch uses it yet | |
| Fixed 120 Hz | Done: set through the vendor's display service before the compositor starts | |
| Wired monitor | Passed on to the display server, tested with a simulated composer; needs a real monitor | |
| Pen as a finger, on both displays, with pressure and button | Done, checked with a simulated pen; needs a real one | |
| Display handover on fold | Done, confirmed by hand | |
| Selfie, ultrawide and telephoto cameras | Fold state and hidden camera ids | medium to large |
| Always-on display | Only the lowest layer supports it | medium |
| Pen tilt and hover in apps | No tablet support in Mir | large |
| Variable refresh, HDR | No path through the stack | large |
| Face unlock, LE Audio | No backend | large |
| UWB | Hardware present; no Ubuntu Touch stack assessed | unknown |
| NFC payments, satellite | No usable stack | unrealistic |

Never write to the charger's `force_*`, `addr`/`data` or `fg_operation` files: they are factory controls.
