//! USB network and log console, set up directly so that it needs neither Android nor usb-moded.

use crate::log;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

pub const GADGET: &str = "/sys/kernel/config/usb_gadget/blanc";
const ROLE: &str = "/sys/bus/platform/devices/a600000.ssusb/mode";
pub const UDC: &str = "a600000.dwc3";
const ADDRESS: &str = "10.15.19.82/24";

pub fn wait_for(path: &str, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while !Path::new(path).exists() {
        if Instant::now() > end {
            return false;
        }
        sleep(Duration::from_millis(100));
    }
    true
}

pub fn ip(args: &[&str]) -> io::Result<()> {
    let s = Command::new("/usr/sbin/ip").args(args).status()?;
    if s.success() { Ok(()) } else { Err(io::Error::other(format!("ip {args:?}: {s}"))) }
}

/// The kernel puts the role in use in brackets, as in `[host] device`.
fn is_host() -> bool {
    let ports = fs::read_dir("/sys/class/typec").into_iter().flatten().flatten();
    ports.into_iter().any(|p| fs::read_to_string(p.path().join("data_role")).is_ok_and(|r| r.contains("[host]")))
}

pub fn run() -> io::Result<()> {
    let udc = format!("/sys/class/udc/{UDC}");
    if !wait_for(&udc, 5) {
        // A dock or a stick is attached, which needs the phone as the host. Changing roles would cut it off.
        if is_host() {
            return Err(io::Error::other("the phone is the USB host, trying again later"));
        }
        // Without the Android side nothing chooses the port's role.
        let r = if wait_for(ROLE, 15) { fs::write(ROLE, "peripheral") } else { Err(io::ErrorKind::NotFound.into()) };
        log(&format!("asked for USB peripheral mode: {r:?}"));
        if !wait_for(&udc, 20) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no USB device controller; are the USB modules loaded?"));
        }
    }
    let w = |p: &str, v: &str| fs::write(format!("{GADGET}/{p}"), v).map_err(|e| io::Error::other(format!("{p}: {e}")));
    for d in ["strings/0x409", "configs/c.1/strings/0x409", "functions/ncm.usb0", "functions/acm.log"] {
        fs::create_dir_all(format!("{GADGET}/{d}"))?;
    }
    let bound = fs::read_to_string(format!("{GADGET}/UDC")).is_ok_and(|s| !s.trim().is_empty());
    if !bound {
        w("idVendor", "0x1209")?; // pid.codes test ids
        w("idProduct", "0x0004")?;
        w("strings/0x409/manufacturer", "blanc")?;
        w("strings/0x409/product", "Motorola Razr Fold")?;
        w("strings/0x409/serialnumber", "blanc-ut")?;
        w("functions/ncm.usb0/dev_addr", "02:00:00:00:52:01")?;
        w("functions/ncm.usb0/host_addr", "02:00:00:00:52:02")?;
        for f in ["ncm.usb0", "acm.log"] {
            let link = format!("{GADGET}/configs/c.1/{f}");
            if !Path::new(&link).exists() {
                symlink(format!("{GADGET}/functions/{f}"), link)?;
            }
        }
        w("UDC", UDC)?;
    }
    let name = fs::read_to_string(format!("{GADGET}/functions/ncm.usb0/ifname"))?;
    let name = name.trim();
    ip(&["addr", "replace", ADDRESS, "dev", name])?;
    ip(&["link", "set", name, "up"])?;
    fs::create_dir_all("/run/blanc")?;
    fs::write(
        "/run/blanc/udhcpd.conf",
        format!("start 10.15.19.100\nend 10.15.19.110\ninterface {name}\nlease_file /run/blanc/udhcpd.leases\noption subnet 255.255.255.0\noption lease 3600\n"),
    )?;
    fs::write("/run/blanc/udhcpd.leases", "")?;
    log(&format!("USB network ready on {name}, {ADDRESS}"));
    Ok(())
}
