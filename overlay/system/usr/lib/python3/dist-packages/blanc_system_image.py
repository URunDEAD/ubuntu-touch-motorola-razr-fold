"""For Ubuntu Touch's update service, which can only be extended in Python."""

from subprocess import check_call

from systemimage.apply import BaseApply
from systemimage.config import config


class Restart(BaseApply):
    """An ordinary restart. The original goes to the recovery, which is Android's on this phone.

    The initramfs carries out a reset that was ordered.
    """

    def apply(self):
        check_call(['/usr/bin/systemctl', 'reboot'])
        config.dbus_service.Rebooting(True)
