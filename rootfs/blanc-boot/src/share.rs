//! Shares the phone's internet connection with the computer on the USB port. Usually `usb-moded` does that.
//!
//! Without it, the computer only gets an address. With it, the phone also becomes the computer's way to the
//! internet and answers its name lookups, so this is off until asked for, see `blanc-share.service`.

use crate::{log, usb};
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;

const FORWARD: &str = "/proc/sys/net/ipv4/ip_forward";
const NETWORK: &str = "10.15.19.0/24";

fn interface() -> io::Result<String> {
    Ok(fs::read_to_string(format!("{}/functions/ncm.usb0/ifname", usb::GADGET))?.trim().to_owned())
}

/// The computer reaches out through the phone. From outside, only answers reach the computer.
fn rules(name: &str) -> [Vec<&str>; 3] {
    [
        vec!["-t", "nat", "POSTROUTING", "-s", NETWORK, "!", "-o", name, "-j", "MASQUERADE"],
        vec!["-t", "filter", "FORWARD", "-o", name, "-j", "DROP"],
        vec!["-t", "filter", "FORWARD", "-o", name, "-m", "conntrack", "--ctstate", "ESTABLISHED,RELATED", "-j", "ACCEPT"],
    ]
}

fn iptables(action: &str, rule: &[&str]) -> bool {
    let (table, rest) = rule.split_at(2);
    Command::new("/usr/sbin/iptables").arg("-w").args(table).arg(action).args(rest).status().is_ok_and(|s| s.success())
}

fn clear(name: &str) {
    for rule in rules(name) {
        while iptables("-D", &rule) {}
    }
}

/// The computer asks for its address again when the connection was away for a moment.
fn renew(name: &str) -> io::Result<()> {
    usb::ip(&["link", "set", name, "down"])?;
    std::thread::sleep(std::time::Duration::from_secs(1));
    usb::ip(&["link", "set", name, "up"])
}

/// Becomes the address and name service. Only returns on failure.
pub fn run() -> io::Result<()> {
    let name = interface()?;
    clear(&name);
    // Each one goes to the top, so the last one is looked at first.
    for rule in rules(&name) {
        if !iptables("-I", &rule) {
            clear(&name);
            return Err(io::Error::other("iptables refused a rule"));
        }
    }
    fs::write(FORWARD, "1")?;
    renew(&name)?;
    log(&format!("sharing the internet connection on {name}"));
    Err(Command::new("/usr/sbin/dnsmasq")
        .args(["--keep-in-foreground", "--conf-file=/dev/null", "--pid-file", "--bind-dynamic", "--except-interface=lo"])
        .arg(format!("--interface={name}"))
        .args(["--dhcp-range=10.15.19.100,10.15.19.110,1h", "--dhcp-leasefile=/run/blanc/share.leases", "--dhcp-authoritative"])
        // NetworkManager writes it when the phone goes online, and dnsmasq notices that.
        .arg("--resolv-file=/run/NetworkManager/resolv.conf")
        .exec())
}

pub fn stop() -> io::Result<()> {
    let name = interface()?;
    clear(&name);
    // A hotspot needs forwarding too and puts its own rules in place.
    let nat = Command::new("/usr/sbin/iptables-save").args(["-t", "nat"]).output()?;
    if !String::from_utf8_lossy(&nat.stdout).contains("MASQUERADE") {
        fs::write(FORWARD, "0")?;
    }
    renew(&name)
}
