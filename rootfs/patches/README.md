# Patches

Changes to UBports packages that this phone needs until they are fixed upstream. Each file names its base.

[`rootfs/build-packages`](../build-packages) builds them all from pinned commits on an arm64 Ubuntu 24.04. Pass its output
directory to the image build as `LOCAL_DEBS`.

`tests/run` checks `mir-android2-panel-switch.patch` on the computer with a simulated composer; its header has the usage.

`camera-app-lenses.patch` and `settings-reverse-charging.patch` are different: they change the preinstalled camera app and the
battery page of the settings, and the image build applies them by itself.

Also needed, without a patch: UBports' `biometryd`, branch `backports/mr-48/ubports/24.04-2.x` (b6cff19), which speaks the
AIDL fingerprint HAL. The packaged version only knows the older HIDL one and crashes.
