#!/vendor/bin/sh
# Replaces the stock script, which can reflash the touch controller and count failures in a
# hardware settings partition. Touch does not need it: init starts odm_tsc by itself.
echo "init.mmi.touch.sh: skipped on Ubuntu Touch" > /dev/kmsg
