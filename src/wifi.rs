//! Join a USB-connected Brother printer to a Wi-Fi network, without the printer's
//! panel or Brother's installer.
//!
//! The printer keeps its network settings as numbered objects read and written over
//! the USB printer interface with Brother's `@PJL ... OBJBRNET` commands — the same
//! ones Brother's own USB wizard sends. We set the network name and key, switch the
//! printer to DHCP, then restart its radio so it associates. The object numbers below
//! were read back from a DCP-1610W and checked against its WLAN report (the MAC and
//! stored SSID matched), and the join was verified end to end: the printer moved from
//! a link-local address to a real DHCP lease on the chosen network.
//!
//! Only the network name and key are written. The key is write-only on the wire here
//! in the sense that we never store it; it is passed straight through to the printer.

use rusb::{Direction, GlobalContext, TransferType};
use std::net::Ipv4Addr;
use std::time::Duration;

const BROTHER_VID: u16 = 0x04f9;

/// Wireless network name (SSID), stored as hex-encoded bytes.
const OBJ_SSID: &str = "458877";
/// Wireless key (passphrase), stored as hex-encoded bytes.
const OBJ_KEY: &str = "458890";
/// Boot method of the wireless interface; `3` is DHCP.
const OBJ_BOOT: &str = "458970.2";
/// Wireless radio on/off; writing 0 then 1 restarts it and forces re-association.
const OBJ_RADIO: &str = "458867";
/// Wireless IPv4 address; link-local (169.254.x) means not yet joined.
const OBJ_IP: &str = "458967.2";

/// `"Nate_WIFI"` → `"4E-61-74-65-5F-57-49-46-49"`, the form OBJBRNET takes for text.
fn hex(s: &str) -> String {
    s.bytes()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join("-")
}

/// A single `DEFAULT` write: `value` is already encoded (hex for text, a plain number otherwise).
fn set_cmd(obj: &str, value: &str) -> String {
    format!("@PJL DEFAULT OBJBRNET=\"{obj}:{value}\"\r\n")
}

/// Reads a dotted IPv4 out of an OBJBRNET hex quad like `A9-FE-0C-22`.
fn parse_ip(hexquad: &str) -> Option<Ipv4Addr> {
    let b: Vec<u8> = hexquad
        .split('-')
        .filter_map(|p| u8::from_str_radix(p, 16).ok())
        .collect();
    match b.as_slice() {
        [a, b, c, d] => Some(Ipv4Addr::new(*a, *b, *c, *d)),
        _ => None,
    }
}

/// The printer has a usable address once it is neither unset (0.0.0.0) nor
/// self-assigned (169.254/16, which means DHCP never answered).
fn is_joined(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified() && !ip.is_link_local()
}

struct Printer {
    handle: rusb::DeviceHandle<GlobalContext>,
    iface: u8,
    bulk_in: u8,
    bulk_out: u8,
}

impl Drop for Printer {
    fn drop(&mut self) {
        let _ = self.handle.release_interface(self.iface);
    }
}

impl Printer {
    /// The first Brother printer on USB, with its printer interface claimed.
    fn open() -> Result<Self, String> {
        let devices = rusb::devices().map_err(|e| format!("can't list USB devices: {e}"))?;
        for device in devices.iter() {
            let Ok(desc) = device.device_descriptor() else {
                continue;
            };
            if desc.vendor_id() != BROTHER_VID {
                continue;
            }
            let Ok(config) = device.active_config_descriptor() else {
                continue;
            };
            for iface in config.interfaces() {
                let Some(alt) = iface.descriptors().find(|a| a.class_code() == 7) else {
                    continue;
                };
                let (mut bin, mut bout) = (None, None);
                for e in alt.endpoint_descriptors() {
                    if e.transfer_type() == TransferType::Bulk {
                        match e.direction() {
                            Direction::In => bin = Some(e.address()),
                            Direction::Out => bout = Some(e.address()),
                        }
                    }
                }
                let (Some(bulk_in), Some(bulk_out)) = (bin, bout) else {
                    continue;
                };
                let handle = device.open().map_err(|e| match e {
                    rusb::Error::Access | rusb::Error::Busy => {
                        "the printer's USB is in use by another program; close it and try again"
                            .to_string()
                    }
                    other => format!("can't open the printer over USB: {other}"),
                })?;
                let _ = handle.set_auto_detach_kernel_driver(true);
                let number = alt.interface_number();
                handle
                    .claim_interface(number)
                    .map_err(|e| format!("can't claim the printer interface: {e}"))?;
                return Ok(Printer {
                    handle,
                    iface: number,
                    bulk_in,
                    bulk_out,
                });
            }
        }
        Err("no Brother printer found on USB; check the cable and that it's switched on".into())
    }

    /// Clears anything the printer still has queued, so the next reply isn't a stale one.
    /// The DCP-1610W delays each reply by one job, so draining first keeps reads aligned.
    fn drain(&self) {
        let mut buf = [0u8; 16384];
        for _ in 0..40 {
            match self
                .handle
                .read_bulk(self.bulk_in, &mut buf, Duration::from_millis(200))
            {
                Ok(n) if n > 0 => continue,
                _ => break,
            }
        }
    }

    /// Sends one UEL-wrapped PJL job (`body` is its `@PJL ...` lines) and returns the reply text.
    fn job(&self, body: &str) -> Result<String, String> {
        let wrapped = format!("\x1b%-12345X@PJL\r\n{body}\x1b%-12345X");
        self.handle
            .write_bulk(self.bulk_out, wrapped.as_bytes(), Duration::from_secs(3))
            .map_err(|e| format!("USB write failed: {e}"))?;
        let mut out = Vec::new();
        let mut buf = [0u8; 16384];
        let mut quiet = 0;
        while quiet < 5 {
            match self
                .handle
                .read_bulk(self.bulk_in, &mut buf, Duration::from_millis(600))
            {
                Ok(0) => quiet += 1,
                Ok(n) => {
                    out.extend_from_slice(&buf[..n]);
                    quiet = 0;
                }
                Err(rusb::Error::Timeout) => quiet += 1,
                Err(e) => return Err(format!("USB read failed: {e}")),
            }
        }
        Ok(String::from_utf8_lossy(&out).replace('\x1b', ""))
    }

    /// Reads the wireless IPv4 address, or None while the printer hasn't reported one.
    fn wireless_ip(&self) -> Option<Ipv4Addr> {
        self.drain();
        let reply = self
            .job(&format!(
                "@PJL DEFAULT OBJBRNET=\"{OBJ_IP}\"\r\n@PJL INQUIRE OBJBRNET\r\n\
                 @PJL DEFAULT OBJBRNET=\"{OBJ_IP}\"\r\n@PJL INQUIRE OBJBRNET\r\n"
            ))
            .ok()?;
        reply
            .lines()
            .filter_map(|l| {
                l.trim()
                    .trim_matches('"')
                    .strip_prefix(&format!("{OBJ_IP}:"))
            })
            .find_map(parse_ip)
    }
}

/// Connects the USB printer to `ssid` with `key` (WPA/WPA2-PSK), over DHCP.
///
/// Writes the network name and key, switches the interface to DHCP, restarts the
/// radio, then waits up to `wait` for the printer to pick up a real address.
/// `Ok(Some(ip))` is a confirmed join; `Ok(None)` means the settings were applied
/// but no DHCP lease arrived — usually the network is out of range or not 2.4 GHz
/// (this printer has no 5 GHz radio). `Err` means the printer couldn't be reached.
pub(crate) fn join_over_usb(
    ssid: &str,
    key: &str,
    wait: Duration,
) -> Result<Option<Ipv4Addr>, String> {
    if ssid.is_empty() {
        return Err("give the Wi-Fi network name".into());
    }
    let p = Printer::open()?;
    p.job(
        &(set_cmd(OBJ_SSID, &hex(ssid)) + &set_cmd(OBJ_KEY, &hex(key)) + &set_cmd(OBJ_BOOT, "3")),
    )?;
    p.job(&set_cmd(OBJ_RADIO, "0"))?;
    std::thread::sleep(Duration::from_secs(3));
    p.job(&set_cmd(OBJ_RADIO, "1"))?;
    let deadline = std::time::Instant::now() + wait;
    loop {
        std::thread::sleep(Duration::from_secs(10));
        if let Some(ip) = p.wireless_ip().filter(|ip| is_joined(*ip)) {
            return Ok(Some(ip));
        }
        if std::time::Instant::now() >= deadline {
            return Ok(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssid_hex_matches_the_printer_encoding() {
        assert_eq!(hex("Nate_WIFI"), "4E-61-74-65-5F-57-49-46-49");
        assert_eq!(hex(""), "");
    }

    #[test]
    fn set_cmd_is_one_default_line() {
        assert_eq!(
            set_cmd("458877", "4E-61"),
            "@PJL DEFAULT OBJBRNET=\"458877:4E-61\"\r\n"
        );
        assert_eq!(
            set_cmd(OBJ_RADIO, "0"),
            "@PJL DEFAULT OBJBRNET=\"458867:0\"\r\n"
        );
    }

    #[test]
    fn ip_parsing_and_join_test() {
        assert_eq!(
            parse_ip("A9-FE-0C-22"),
            Some(Ipv4Addr::new(169, 254, 12, 34))
        );
        assert_eq!(
            parse_ip("0A-98-3B-32"),
            Some(Ipv4Addr::new(10, 152, 59, 50))
        );
        assert_eq!(parse_ip("FF-FF"), None);
        assert!(
            !is_joined(Ipv4Addr::new(169, 254, 12, 34)),
            "link-local is not joined"
        );
        assert!(!is_joined(Ipv4Addr::new(0, 0, 0, 0)), "unset is not joined");
        assert!(
            is_joined(Ipv4Addr::new(10, 152, 59, 50)),
            "a DHCP lease is joined"
        );
    }
}
