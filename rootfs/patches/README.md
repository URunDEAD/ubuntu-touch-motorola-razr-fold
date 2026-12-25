# Patches

Changes to UBports packages that this phone needs until they are fixed upstream. Each file names its base.

Build the packages for arm64 on Ubuntu 24.04 with the UBports 24.04-2.x repository (`dpkg-buildpackage -b`),
put the `.deb` files in one directory and pass it to the image build as `LOCAL_DEBS`.

`camera-app-lenses.patch` is different: it changes the preinstalled camera app, and the image build applies it by itself.

Also needed, without a patch: UBports' `biometryd`, branch `backports/mr-48/ubports/24.04-2.x` (b6cff19), which speaks the
AIDL fingerprint HAL. The packaged version only knows the older HIDL one and crashes.
