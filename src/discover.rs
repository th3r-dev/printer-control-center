//! Finding printers on the network (mDNS) and on a USB cable.

use crate::*;

pub(crate) const MDNS_SERVICES: [&str; 3] = ["_pdl-datastream._tcp.local", "_ipp._tcp.local", "_printer._tcp.local"];

/// A DNS name at `pos`, following compression pointers. Returns the name and
/// the offset just past it in the original record.
pub(crate) fn dns_name(buf: &[u8], mut pos: usize) -> Option<(String, usize)> {
    let (mut labels, mut end) = (Vec::new(), None);
    for _ in 0..128 {
        let len = *buf.get(pos)? as usize;
        if len & 0xC0 == 0xC0 {
            end.get_or_insert(pos + 2);
            pos = ((len & 0x3F) << 8) | *buf.get(pos + 1)? as usize;
        } else if len == 0 {
            return Some((labels.join("."), end.unwrap_or(pos + 1)));
        } else {
            labels.push(String::from_utf8_lossy(buf.get(pos + 1..pos + 1 + len)?).into_owned());
            pos += 1 + len;
        }
    }
    None // pointer loop
}

#[derive(Default)]
pub(crate) struct Mdns {
    pub(crate) instances: Vec<String>,
    pub(crate) srv: BTreeMap<String, String>,
    pub(crate) txt: BTreeMap<String, BTreeMap<String, String>>,
    pub(crate) a: BTreeMap<String, Ipv4Addr>,
}

pub(crate) fn parse_mdns(buf: &[u8], m: &mut Mdns) -> Option<()> {
    let u16at = |p: usize| Some(u16::from_be_bytes([*buf.get(p)?, *buf.get(p + 1)?]) as usize);
    let mut pos = 12;
    for _ in 0..u16at(4)? {
        pos = dns_name(buf, pos)?.1 + 4;
    }
    for _ in 0..u16at(6)? + u16at(8)? + u16at(10)? {
        let (name, p) = dns_name(buf, pos)?;
        let (kind, len, data) = (u16at(p)?, u16at(p + 8)?, p + 10);
        let rdata = buf.get(data..data + len)?;
        match kind {
            12 => m.instances.push(dns_name(buf, data)?.0),
            33 => {
                m.srv.insert(name, dns_name(buf, data + 6)?.0.to_ascii_lowercase());
            }
            16 => {
                let (mut kv, mut i) = (BTreeMap::new(), 0);
                while let Some(&l) = rdata.get(i) {
                    let s = String::from_utf8_lossy(rdata.get(i + 1..i + 1 + l as usize)?);
                    if let Some((k, v)) = s.split_once('=') {
                        kv.insert(k.to_ascii_lowercase(), v.to_string());
                    }
                    i += 1 + l as usize;
                }
                m.txt.insert(name, kv);
            }
            1 if len == 4 => {
                m.a.insert(name.to_ascii_lowercase(), Ipv4Addr::new(rdata[0], rdata[1], rdata[2], rdata[3]));
            }
            _ => {}
        }
        pos = data + len;
    }
    Some(())
}

/// Brand, model and series from the printer's mDNS TXT record, e.g.
/// ty="Brother DCP-1610W series" → Brother / DCP-1610W / DCP.
pub(crate) fn describe(txt: &BTreeMap<String, String>, fallback: &str) -> (String, String, String, String) {
    let name = txt.get("ty").cloned().unwrap_or_else(|| fallback.to_string());
    let brand = txt
        .get("usb_mfg")
        .cloned()
        .unwrap_or_else(|| name.split_whitespace().next().unwrap_or("Unknown").to_string());
    let model = txt.get("usb_mdl").cloned().unwrap_or_else(|| name.trim_start_matches(brand.as_str()).trim().to_string());
    let model = model.trim_end_matches(" series").trim().to_string();
    let series: String = model.chars().take_while(char::is_ascii_alphabetic).collect::<String>().to_ascii_uppercase();
    (name, brand, model, series)
}

pub(crate) fn printers_from(m: &Mdns) -> Vec<Value> {
    let mut by_id = BTreeMap::new();
    for inst in &m.instances {
        let Some(hostname) = m.srv.get(inst) else { continue };
        let id: String = hostname.split('.').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        if !valid_id(&id) || by_id.contains_key(&id) {
            continue;
        }
        let host = m.a.get(hostname).map(|ip| ip.to_string()).unwrap_or_else(|| hostname.trim_end_matches('.').to_string());
        let empty = BTreeMap::new();
        let label = inst.split("._").next().unwrap_or(inst);
        let (name, brand, model, series) = describe(m.txt.get(inst).unwrap_or(&empty), label);
        let supported = brand.eq_ignore_ascii_case("brother");
        by_id.insert(id.clone(), json!({
            "id": id, "name": name, "brand": brand, "model": model, "series": series,
            "host": host, "supported": supported,
        }));
    }
    by_id.into_values().collect()
}

/// Ask the network which printers are there. Sent from an ordinary port, so
/// printers answer us directly (mDNS "legacy unicast") and no daemon is needed.
/// A Brother printer typed in by address, for when mDNS finds nothing: its
/// status page, e.g. `<title>Brother DCP-1610W series</title>`, read like a TXT record.
pub(crate) fn printer_from_page(host: &str, page: &str) -> Option<Value> {
    if !page.contains("Brother") {
        return None;
    }
    let text_of = |tag: &str| {
        let rest = &page[page.find(&format!("<{tag}"))?..];
        let text = unescape(rest[rest.find('>')? + 1..].split('<').next()?.trim());
        Some(text).filter(|t| !t.is_empty())
    };
    let title = text_of("title").or_else(|| text_of("h1"))?;
    let ty = if title.starts_with("Brother") { title } else { format!("Brother {title}") };
    let (name, _, model, series) = describe(&BTreeMap::from([("ty".to_string(), ty)]), host);
    Some(json!({
        "id": format!("ip-{}", host.replace('.', "-")), "name": name, "brand": "Brother",
        "model": model, "series": series, "host": host, "supported": true,
    }))
}

// ponytail: one network interface (the default route); enough for a laptop.
pub(crate) fn discover() -> Vec<Value> {
    let mut query = vec![0, 0, 0, 0, 0, MDNS_SERVICES.len() as u8, 0, 0, 0, 0, 0, 0];
    for service in MDNS_SERVICES {
        for label in service.split('.') {
            query.push(label.len() as u8);
            query.extend(label.as_bytes());
        }
        query.extend([0, 0, 12, 0, 1]); // PTR, IN
    }
    let mut m = Mdns::default();
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return Vec::new() };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(50)));
    let start = std::time::Instant::now();
    let mut buf = [0u8; 9000];
    let (mut sends, mut last_reply) = (0u32, None::<std::time::Instant>);
    // Printers answer within a few tens of ms. Stop 400 ms after the last answer,
    // or after 2.5 s when nothing answers at all.
    // ponytail: a printer that answers later than that is missed; Scan again finds it.
    while start.elapsed() < Duration::from_millis(2500) && last_reply.is_none_or(|t| t.elapsed() < Duration::from_millis(400)) {
        // Ask twice, 300 ms apart, in case a packet is lost.
        if sends < 2 && start.elapsed() >= Duration::from_millis(300 * u64::from(sends)) {
            let _ = sock.send_to(&query, "224.0.0.251:5353");
            sends += 1;
        }
        if let Ok(n) = sock.recv(&mut buf) {
            let _ = parse_mdns(&buf[..n], &mut m);
            last_reply = Some(std::time::Instant::now());
        }
    }
    printers_from(&m)
}

/// Whether anything answers on the printer's web port.
pub(crate) fn answers(host: &str) -> bool {
    (host, 80)
        .to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .is_some_and(|a| TcpStream::connect_timeout(&a, Duration::from_millis(800)).is_ok())
}

/// A saved network printer that stopped answering at its address (DHCP gave it a new one,
/// or this computer joined the printer's network), found again by its mDNS name and saved.
/// Printers added by address have no mDNS name, so they stay where they were.
// ponytail: an unreachable printer costs ~3 s per request while it's off; cache misses if polling hurts.
pub(crate) fn locate(mut p: Value) -> Value {
    if usb_key(&p).is_some() || answers(p["host"].as_str().unwrap_or("")) {
        return p;
    }
    if let Some(found) = discover().into_iter().find(|f| f["id"] == p["id"] && f["host"] != p["host"]) {
        p["host"] = found["host"].clone();
        let _ = save_printer(&p);
    }
    p
}

// --- printers on a USB cable -------------------------------------------------
//
// A USB printer is saved like a network one, with `host: "usb"` and the device's key
// (a hash of its serial number, never the serial) instead of an address. Its status comes
// from PJL and the IEEE 1284 port status. Its settings live on its web pages, which only
// exist on the network.

pub(crate) const USB_SETTINGS: &str = "Settings need the printer on Wi-Fi: its settings pages aren't available over USB.";
pub(crate) const USB_GONE: &str = "The printer isn't connected over USB. Check the cable and that it's switched on.";

/// The key of a printer saved as a USB printer; `None` for one on the network.
pub(crate) fn usb_key(p: &Value) -> Option<&str> {
    p["usb_key"].as_str().filter(|_| p["transport"] == "usb")
}

/// What a USB printer looks like in a scan and in its file. `model` is the device id's
/// MDL, e.g. "DCP-1610W series".
pub(crate) fn usb_entry(model: &str, key: &str) -> Value {
    let ty = if model.starts_with("Brother") { model.to_string() } else { format!("Brother {model}") };
    let (name, _, model, series) = describe(&BTreeMap::from([("ty".to_string(), ty)]), "Brother");
    json!({
        "id": format!("usb-{key}"), "name": name, "brand": "Brother", "model": model, "series": series,
        "host": "usb", "transport": "usb", "usb_key": key, "supported": true,
    })
}

pub(crate) fn usb_printers() -> Vec<Value> {
    brother_netscan::usb::find().iter().map(|u| usb_entry(u.model(), u.key())).collect()
}

/// The USB printer with this key, when it's plugged in and on.
pub(crate) fn usb_device(key: &str) -> Option<brother_netscan::usb::UsbPrinter> {
    brother_netscan::usb::find().into_iter().find(|u| u.key() == key)
}

/// macOS lets one claim on the printer interface at a time, so this app's status calls and
/// print jobs take turns.
pub(crate) static USB_PRINTER_IF: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Status level from a PJL `INFO STATUS` code and the port status byte:
/// - error: paper empty or the error bit in the port status, or a 4xxxx code (paper out,
///   jam, cover open and other conditions that stop printing)
/// - warning: 102xx and 103xx (Brother's warnings, e.g. 10209 Toner Low) and 3xxxx
///   (conditions the printer continues through)
/// - ok: 100xx and 101xx (10001 ready, 10006, and busy states such as warming up or printing)
/// - unknown: no code, or one outside these ranges
pub(crate) fn usb_level(code: Option<u32>, port: Option<brother_netscan::usb::PortStatus>) -> &'static str {
    match (code, port) {
        (_, Some(s)) if s.paper_empty() || !s.no_error() => "error",
        (Some(40000..=49999), _) => "error",
        (Some(10200..=10399 | 30000..=39999), _) => "warning",
        (Some(10000..=10199), _) => "ok",
        _ => "unknown",
    }
}

/// A USB printer's status, shaped like the network one: `lcd` is the PJL DISPLAY text,
/// `maintenance` has the page counter. USB doesn't report the toner level.
pub(crate) fn usb_status(info_status: &str, info_pagecount: &str, port: Option<brother_netscan::usb::PortStatus>) -> Value {
    use brother_netscan::usb::pjl_fields;
    let get = |reply, key: &str| pjl_fields(reply).into_iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.to_string());
    let code = get(info_status, "CODE").and_then(|c| c.parse::<u32>().ok());
    let pages = get(info_pagecount, "PAGECOUNT").and_then(|n| n.parse::<u64>().ok());
    let maintenance = match pages {
        Some(n) => json!([{ "title": "Device Status", "rows": [{ "label": "Page Counter", "value": n.to_string() }] }]),
        None => json!([]),
    };
    json!({
        "host": "usb", "transport": "usb",
        "lcd": get(info_status, "DISPLAY").unwrap_or_default(), "level": usb_level(code, port), "code": code,
        "toner": null, "supplies": [], "supplies_note": "The toner level isn't reported over USB.",
        "page_count": pages, "maintenance": maintenance,
    })
}

/// Reads a USB printer's status: port status, PJL INFO STATUS and INFO PAGECOUNT (about 1 s).
pub(crate) fn usb_status_of(key: &str) -> Result<Value, ApiReply> {
    let dev = usb_device(key).ok_or_else(|| fail(502, USB_GONE))?;
    // A print job holds the interface while it sends; wait a little, then say so.
    let start = std::time::Instant::now();
    let _turn = loop {
        match USB_PRINTER_IF.try_lock() {
            Ok(g) => break g,
            Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(_) if start.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return Err(fail(503, "The printer is taking a print job over USB. Its status shows again when that's done.")),
        }
    };
    let status = dev.pjl("INFO STATUS").map_err(|e| usb_fail(&e))?;
    let pages = dev.pjl("INFO PAGECOUNT").unwrap_or_default();
    Ok(usb_status(&status, &pages, dev.port_status().ok()))
}

pub(crate) fn usb_fail(e: &io::Error) -> ApiReply {
    match e.kind() {
        io::ErrorKind::ResourceBusy => fail(409, "Another program on this computer is using the printer over USB, such as a print queue. Try again when it's done."),
        _ => fail(502, "Can't reach the printer over USB. Check the cable and that it's switched on."),
    }
}
