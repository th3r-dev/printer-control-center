//! The printer's own web pages: reading its HTML, checking input, and its HTTP client.

use crate::*;

pub(crate) const STATUS_PAGE: &str = "/general/status.html";
pub(crate) const WIFI_PAGE: &str = "/net/wireless/wireless.html";
pub(crate) const TCPIP_PAGE: &str = "/net/wireless/tcpip.html";

// Field codes on the printer's forms, read from its pages (firmware 2014).
pub(crate) const WIFI_MODE: &str = "B43e";
pub(crate) const WIFI_SSID: &str = "B4aa";
pub(crate) const WIFI_AUTH: &str = "B43f";
pub(crate) const WIFI_ENC: &str = "B440";
pub(crate) const WIFI_PASS: &str = "B4c4";
pub(crate) const IP_ADDR: &str = "B425";
pub(crate) const IP_MASK: &str = "B426";
pub(crate) const IP_GW: &str = "B427";
pub(crate) const IP_METHOD: &str = "B428";
// BOOTP (5) and RARP (6) are left out on purpose: nothing at home answers them.
pub(crate) const METHODS: [(&str, &str); 3] = [("auto", "0"), ("dhcp", "3"), ("static", "7")];

// ponytail: the printer draws toner as an image whose height is the level.
// 56 px = full is a guess; adjust after fitting a new cartridge.
pub(crate) const TONER_FULL_PX: u32 = 56;

pub(crate) const PAGE: &str = include_str!("../index.html");

pub(crate) type Errors = BTreeMap<&'static str, String>;

#[derive(Debug)]
pub(crate) enum Fail {
    Unreachable(String),
    Password(String),
    Refused(String),
    Invalid(Errors),
    /// The printer dropped the connection while applying a Wi-Fi or IP change.
    WentOffline,
}

impl From<io::Error> for Fail {
    fn from(_: io::Error) -> Self {
        Fail::Unreachable("Can't reach the printer. Check it's on and on the same Wi-Fi.".into())
    }
}

// --- reading the printer's HTML ---------------------------------------------

pub(crate) struct Tag {
    pub(crate) name: String,
    pub(crate) attrs: Vec<(String, String)>,
    /// Byte offset just past the tag's `>`.
    pub(crate) end: usize,
}

impl Tag {
    pub(crate) fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    pub(crate) fn has(&self, key: &str) -> bool {
        self.attr(key).is_some()
    }
}

/// Every start tag with its attributes. Enough for the printer's simple,
/// machine-written pages; not a general HTML parser.
pub(crate) fn tags(page: &str) -> Vec<Tag> {
    let mut out = Vec::new();
    let mut rest = 0;
    while let Some(lt) = page[rest..].find('<').map(|i| rest + i) {
        let Some(gt) = page[lt..].find('>').map(|i| lt + i) else { break };
        rest = gt + 1;
        let inner = page[lt + 1..gt].trim_end_matches('/');
        if inner.starts_with(['/', '!', '?']) {
            continue;
        }
        let name_len = inner.find(|c: char| c.is_whitespace()).unwrap_or(inner.len());
        let mut attrs = Vec::new();
        let mut s = &inner[name_len..];
        loop {
            s = s.trim_start();
            if s.is_empty() {
                break;
            }
            let key_len = s.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(s.len());
            let key = s[..key_len].to_ascii_lowercase();
            s = s[key_len..].trim_start();
            let mut value = String::new();
            if let Some(after) = s.strip_prefix('=') {
                let after = after.trim_start();
                let (v, next) = match after.chars().next() {
                    Some(q @ ('"' | '\'')) => {
                        let close = after[1..].find(q).map_or(after.len(), |i| i + 1);
                        (&after[1..close], &after[(close + 1).min(after.len())..])
                    }
                    _ => {
                        let n = after.find(char::is_whitespace).unwrap_or(after.len());
                        (&after[..n], &after[n..])
                    }
                };
                value = unescape(v);
                s = next;
            }
            attrs.push((key, value));
        }
        out.push(Tag { name: inner[..name_len].to_ascii_lowercase(), attrs, end: gt + 1 });
    }
    out
}

pub(crate) fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(semi) = rest.find(';').filter(|&n| n <= 8) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..semi];
        let ch = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            e if e.starts_with("#x") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&rest[..=semi]),
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// A form with the values a browser would submit (disabled fields left out).
#[derive(Debug, Default)]
pub(crate) struct Form {
    pub(crate) action: String,
    pub(crate) fields: BTreeMap<String, String>,
    pub(crate) passwords: Vec<String>,
}

pub(crate) fn forms(page: &str) -> Vec<Form> {
    let mut out: Vec<Form> = Vec::new();
    let mut select: Option<String> = None;
    for t in tags(page) {
        if t.name == "form" {
            out.push(Form { action: t.attr("action").unwrap_or("").into(), ..Default::default() });
            continue;
        }
        let Some(form) = out.last_mut() else { continue };
        let name = t.attr("name").map(str::to_string);
        match (t.name.as_str(), name) {
            ("input", Some(name)) if !t.has("disabled") => {
                let kind = t.attr("type").unwrap_or("text").to_ascii_lowercase();
                let value = t.attr("value").unwrap_or("").to_string();
                match kind.as_str() {
                    "password" => {
                        form.passwords.push(name.clone());
                        form.fields.insert(name, value);
                    }
                    "radio" | "checkbox" => {
                        if t.has("checked") {
                            form.fields.insert(name, value);
                        }
                    }
                    "button" | "submit" | "reset" | "image" => {}
                    _ => {
                        form.fields.insert(name, value);
                    }
                }
            }
            ("select", Some(name)) if !t.has("disabled") => select = Some(name),
            ("option", _) => {
                if let Some(sel) = &select
                    && (t.has("selected") || !form.fields.contains_key(sel))
                {
                    form.fields.insert(sel.clone(), t.attr("value").unwrap_or("").into());
                }
            }
            _ => {}
        }
        if t.name != "option" && t.name != "select" {
            select = None; // options only follow their own <select>
        }
    }
    out
}

pub(crate) fn form_with(page: &str, field: &str) -> Option<Form> {
    forms(page).into_iter().find(|f| f.fields.contains_key(field))
}

pub(crate) fn parse_status(page: &str) -> Value {
    let all = tags(page);
    let moni = all.iter().find(|t| t.attr("class").is_some_and(|c| c.starts_with("moni ")));
    let lcd = moni.map(|t| {
        let text = &page[t.end..];
        unescape(text[..text.find('<').unwrap_or(text.len())].trim())
    });
    let level = match moni.and_then(|t| t.attr("class")).map(|c| c.trim_start_matches("moni ")) {
        Some("moniOk") => "ok",
        Some("moniWarning") => "warning",
        Some("moniError") => "error",
        _ => "unknown",
    };
    let toner = all
        .iter()
        .find(|t| t.attr("class") == Some("tonerremain"))
        .and_then(|t| t.attr("height")?.parse::<u32>().ok())
        .map(|px| (px * 100 / TONER_FULL_PX).min(100));
    json!({ "lcd": lcd.unwrap_or_default(), "level": level, "toner": toner })
}

// --- checking input before it reaches the printer ---------------------------

pub(crate) fn validate_wifi(ssid: &str, passphrase: &str) -> Errors {
    let mut e = Errors::new();
    if !(1..=32).contains(&ssid.len()) {
        e.insert("ssid", "Enter the network name (1 to 32 characters).".into());
    }
    let hex64 = passphrase.len() == 64 && passphrase.chars().all(|c| c.is_ascii_hexdigit());
    let ascii = (8..=63).contains(&passphrase.len()) && passphrase.chars().all(|c| (' '..='~').contains(&c));
    if !(hex64 || ascii) {
        e.insert("passphrase", "Wi-Fi passwords are 8 to 63 letters, numbers or symbols.".into());
    }
    e
}

pub(crate) fn validate_network(method: &str, ip: &str, mask: &str, gateway: &str) -> Errors {
    let mut e = Errors::new();
    if !METHODS.iter().any(|(m, _)| *m == method) {
        e.insert("method", "Choose Auto, DHCP or Static.".into());
        return e;
    }
    if method != "static" {
        return e;
    }
    let Ok(addr) = ip.parse::<Ipv4Addr>().map(u32::from) else {
        e.insert("ip", "Enter an address like 192.168.1.50.".into());
        return e;
    };
    let mask_bits = mask.parse::<Ipv4Addr>().map(u32::from);
    let Some(m) = mask_bits.ok().filter(|m| m.leading_ones() + m.trailing_zeros() == 32 && (8..=30).contains(&m.leading_ones())) else {
        e.insert("mask", "Enter a subnet mask like 255.255.255.0.".into());
        return e;
    };
    let (network, broadcast) = (addr & m, (addr & m) | !m);
    let subnet = format!("{}/{}", Ipv4Addr::from(network), m.leading_ones());
    if addr == network || addr == broadcast {
        e.insert("ip", format!("{ip} is the network or broadcast address of {subnet}. Pick another last number."));
    }
    match gateway.parse::<Ipv4Addr>().map(u32::from) {
        Err(_) => {
            e.insert("gateway", "Enter your router's address, like 192.168.1.1.".into());
        }
        Ok(gw) if gw & m != network => {
            e.insert("gateway", format!("The gateway must be inside {subnet}."));
        }
        Ok(gw) if gw == addr => {
            e.insert("gateway", "The gateway is your router, not the printer. Use a different address.".into());
        }
        Ok(_) => {}
    }
    e
}

// --- talking to the printer -------------------------------------------------

pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) location: String,
    pub(crate) cookies: Vec<String>,
    pub(crate) body: String,
}

/// One HTTP reply: headers, then `Content-Length` bytes of body (or up to EOF
/// when there's no length).
pub(crate) fn read_reply(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let (mut raw, mut buf) = (Vec::new(), [0u8; 16384]);
    let mut want: Option<usize> = None;
    loop {
        if let Some(total) = want
            && raw.len() >= total
        {
            raw.truncate(total);
            return Ok(raw);
        }
        let n = match r.read(&mut buf) {
            Ok(0) => return Ok(raw),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if !raw.is_empty() && want.is_none() && matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Ok(raw),
            Err(e) => return Err(e),
        };
        raw.extend_from_slice(&buf[..n]);
        if want.is_none()
            && let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n")
        {
            let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
            let length = head.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<usize>().ok());
            // Without a length the body runs to EOF; a 3xx/no-body reply has length 0.
            want = Some(length.map_or(usize::MAX, |n| end + 4 + n));
        }
    }
}

pub(crate) fn urlencode(fields: &BTreeMap<String, String>) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                b' ' => "+".into(),
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    fields.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

/// One session with the printer: a fresh cookie jar per phone request.
pub(crate) struct Printer {
    pub(crate) host: String,
    pub(crate) cookie: String,
}

impl Printer {
    pub(crate) fn new(host: &str) -> Self {
        Printer { host: host.into(), cookie: String::new() }
    }

    /// HTTP/1.0 with `Connection: close`, so the reply is never chunked. Reads
    /// exactly `Content-Length` bytes: the printer keeps the socket open about a
    /// second after replying, so waiting for EOF made every request ~1.2 s.
    pub(crate) fn send(&self, method: &str, path: &str, body: &str) -> io::Result<Reply> {
        let addr = (self.host.as_str(), 80)
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no address"))?;
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
        s.set_read_timeout(Some(Duration::from_secs(15)))?;
        let mut req = format!("{method} {path} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n", self.host);
        if !self.cookie.is_empty() {
            req += &format!("Cookie: {}\r\n", self.cookie);
        }
        if method == "POST" {
            req += &format!("Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n", body.len());
        }
        s.write_all(format!("{req}\r\n{body}").as_bytes())?;
        let raw = read_reply(&mut s)?;
        let text = String::from_utf8_lossy(&raw);
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let mut lines = head.lines();
        let status = lines.next().and_then(|l| l.split_whitespace().nth(1)?.parse().ok()).unwrap_or(0);
        let (mut location, mut cookies) = (String::new(), Vec::new());
        for line in lines {
            let Some((k, v)) = line.split_once(':') else { continue };
            match k.trim().to_ascii_lowercase().as_str() {
                "location" => location = v.trim().into(),
                // A cookie dated 1970 is the server telling us to delete it.
                "set-cookie" if !v.contains("1970") => {
                    cookies.extend(v.split(';').next().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()))
                }
                _ => {}
            }
        }
        Ok(Reply { status, location, cookies, body: body.into() })
    }

    /// GET a settings page. The printer answers 302 → /etc/loginerror.html
    /// when the session isn't signed in.
    pub(crate) fn page(&self, path: &str) -> Result<String, Fail> {
        let r = self.send("GET", path, "")?;
        if r.status == 302 && r.location.contains("loginerror") {
            return Err(Fail::Password("That password didn't work. Use the printer's admin password.".into()));
        }
        Ok(r.body)
    }

    /// Sign in through the login box on the status page.
    pub(crate) fn login(&mut self, password: &str) -> Result<(), Fail> {
        if password.is_empty() {
            return Err(Fail::Password("Enter the printer's admin password.".into()));
        }
        let page = self.page(STATUS_PAGE)?;
        let Some(mut form) = form_with(&page, "loginurl").filter(|f| !f.passwords.is_empty()) else {
            return Ok(()); // No password set on the printer: pages are open.
        };
        form.fields.insert(form.passwords[0].clone(), password.into());
        let action = if form.action.is_empty() { STATUS_PAGE.into() } else { form.action.clone() };
        let r = self.send("POST", &action, &urlencode(&form.fields))?;
        // Firmware flaw: a wrong password still gets a session cookie that opens
        // the settings pages, only marked expired with a redirect to passerror.
        // A browser drops it; we must refuse it ourselves.
        if r.location.contains("passerror") {
            return Err(Fail::Password("That password didn't work. Use the printer's admin password.".into()));
        }
        self.cookie = r.cookies.join("; ");
        Ok(())
    }

    pub(crate) fn open_form(&self, path: &str, field: &str) -> Result<Form, Fail> {
        form_with(&self.page(path)?, field)
            .ok_or_else(|| Fail::Refused("The printer's settings page looks different than expected.".into()))
    }

    pub(crate) fn settings(&self) -> Result<Value, Fail> {
        let wifi = self.open_form(WIFI_PAGE, WIFI_SSID)?;
        let net = self.open_form(TCPIP_PAGE, IP_ADDR)?;
        let f = |k: &str| net.fields.get(k).cloned().unwrap_or_default();
        let method = METHODS.iter().find(|(_, code)| *code == f(IP_METHOD)).map_or("other", |(m, _)| *m);
        Ok(json!({
            "wifi": { "ssid": wifi.fields[WIFI_SSID] },
            "network": { "method": method, "ip": f(IP_ADDR), "mask": f(IP_MASK), "gateway": f(IP_GW) },
        }))
    }

    /// Re-submit the page's own form with `changes` on top, like a browser would.
    pub(crate) fn submit(&self, path: &str, field: &str, changes: &[(&str, &str)]) -> Result<(), Fail> {
        let mut form = self.open_form(path, field)?;
        for (k, v) in changes {
            form.fields.insert(k.to_string(), v.to_string());
        }
        let dir = &path[..=path.rfind('/').unwrap_or(0)];
        let action = match form.action.as_str() {
            "" => path.to_string(),
            a if a.starts_with('/') => a.to_string(),
            a => format!("{dir}{a}"),
        };
        // Losing the connection mid-reply means the printer is applying the change;
        // failing to connect at all means it never got it.
        let r = self.send("POST", &action, &urlencode(&form.fields)).map_err(|e| match e.kind() {
            io::ErrorKind::ConnectionRefused | io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable | io::ErrorKind::NotFound => Fail::from(e),
            _ => Fail::WentOffline,
        })?;
        if r.status == 302 && r.location.contains("loginerror") {
            return Err(Fail::Password("The printer signed you out. Unlock settings again.".into()));
        }
        let problem = tags(&r.body)
            .into_iter()
            .find(|t| t.attr("class") == Some("errorLabel"))
            .map(|t| unescape(r.body[t.end..].split('<').next().unwrap_or("").trim()));
        match problem {
            Some(msg) if !msg.is_empty() => Err(Fail::Refused(format!("The printer refused it: {msg}"))),
            _ => Ok(()),
        }
    }
}

// --- the local web app --------------------------------------------------------

/// Status and settings calls for one printer at `host`.
pub(crate) fn printer_action(host: &str, method: &str, action: &str, body: &str) -> (u16, Value) {
    let req: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let s = |k: &str| req.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut p = Printer::new(host);
    let result: Result<Value, Fail> = match (method, action) {
        ("GET", "status") => p.page(STATUS_PAGE).map(|page| {
            let mut v = parse_status(&page);
            v["host"] = json!(host);
            // Real percentages from the maintenance page beat the status bar estimate.
            if let Ok(info) = p.page(INFO_PAGE).map(|i| maintenance(&i)) {
                if let Some(t) = info["supplies"].as_array().into_iter().flatten().find(|s| s["name"].as_str().is_some_and(|n| n.starts_with("Toner"))) {
                    v["toner"] = json!(t["percent"].as_f64().map(|p| p.round() as u64));
                }
                v["supplies"] = info["supplies"].clone();
                v["maintenance"] = json!(info["sections"]);
            }
            v
        }),
        ("POST", "settings") => p.login(&s("password")).and_then(|_| p.settings()),
        ("POST", "wifi") => {
            let (ssid, pass) = (s("ssid").trim().to_string(), s("passphrase"));
            let e = validate_wifi(&ssid, &pass);
            if !e.is_empty() {
                Err(Fail::Invalid(e))
            } else {
                p.login(&s("password")).and_then(|_| {
                    p.submit(WIFI_PAGE, WIFI_SSID, &[
                        (WIFI_MODE, "1"), // Infrastructure
                        (WIFI_SSID, &ssid),
                        (WIFI_AUTH, "3"), // WPA/WPA2-PSK
                        (WIFI_ENC, "4"),  // AES
                        (WIFI_PASS, &pass),
                    ])
                })
                .map(|_| json!({ "ok": true }))
            }
        }
        ("POST", "network") => {
            let (m, ip, mask, gw) = (s("method"), s("ip"), s("mask"), s("gateway"));
            let (ip, mask, gw) = (ip.trim(), mask.trim(), gw.trim());
            let e = validate_network(&m, ip, mask, gw);
            if !e.is_empty() {
                Err(Fail::Invalid(e))
            } else {
                let code = METHODS.iter().find(|(k, _)| *k == m).map(|(_, c)| *c).unwrap_or("0");
                let mut changes = vec![(IP_METHOD, code)];
                if m == "static" {
                    changes.extend([(IP_ADDR, ip), (IP_MASK, mask), (IP_GW, gw)]);
                }
                p.login(&s("password")).and_then(|_| p.submit(TCPIP_PAGE, IP_ADDR, &changes)).map(|_| json!({ "ok": true }))
            }
        }
        _ => return (404, json!({ "error": "Not found" })),
    };
    match result {
        Ok(v) => (200, v),
        Err(Fail::Unreachable(msg)) => (502, json!({ "error": msg })),
        Err(Fail::Password(msg)) => (401, json!({ "errors": { "password": msg } })),
        Err(Fail::Refused(msg)) => (422, json!({ "error": msg })),
        Err(Fail::Invalid(e)) => (422, json!({ "errors": e })),
        Err(Fail::WentOffline) => (200, json!({ "ok": true, "note": "The printer went offline to apply the change." })),
    }
}
