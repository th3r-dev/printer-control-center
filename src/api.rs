//! The HTTP API and the server: one dispatch() for the server and the CLI.

use crate::*;

#[derive(Default)]
pub(crate) struct App {
    /// The latest scan. Adding a printer takes its details from here, never
    /// from the page, so nobody on the network can point the app (and the
    /// admin password typed into it) at a host of their choosing.
    pub(crate) last_scan: Vec<Value>,
}

pub(crate) fn route(app: &std::sync::Mutex<App>, method: &str, url: &str, body: &str) -> (u16, Value) {
    let parts: Vec<&str> = url.trim_matches('/').split('/').collect();
    let req: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    match (method, parts.as_slice()) {
        ("GET", ["api", "printers"]) => (200, json!({ "printers": saved_printers() })),
        ("GET", ["api", "discover"]) => {
            let mut found = discover();
            found.extend(usb_printers());
            for p in &mut found {
                let saved = p["id"].as_str().and_then(load_printer);
                if let Some(mut s) = saved.clone().filter(|s| s["host"] != p["host"]) {
                    s["host"] = p["host"].clone(); // it moved; keep its file current
                    let _ = save_printer(&s);
                }
                *p = with_file(p.take(), saved.is_some());
            }
            app.lock().unwrap_or_else(|e| e.into_inner()).last_scan = found.clone();
            (200, json!({ "printers": found }))
        }
        ("POST", ["api", "wifi-usb"]) => {
            let ssid = req["ssid"].as_str().unwrap_or("").trim();
            let key = req["password"].as_str().unwrap_or("");
            if ssid.is_empty() {
                return (422, json!({ "errors": { "ssid": "Enter the Wi-Fi network name." } }));
            }
            match join_over_usb(ssid, key, std::time::Duration::from_secs(60)) {
                Ok(Some(ip)) => (200, json!({ "joined": true, "ip": ip.to_string(), "ssid": ssid })),
                Ok(None) => (200, json!({ "joined": false, "ssid": ssid,
                    "error": "Settings applied, but the printer got no address. Check the network is on, in range, and 2.4 GHz (this printer has no 5 GHz)." })),
                Err(msg) => (502, json!({ "joined": false, "error": msg })),
            }
        }
        ("POST", ["api", "printers"]) => {
            let id = req["id"].as_str().unwrap_or("");
            let last_scan = app.lock().unwrap_or_else(|e| e.into_inner()).last_scan.clone();
            match last_scan.iter().find(|p| p["id"] == id) {
                None => (404, json!({ "error": "That printer isn't in the latest scan. Scan again." })),
                Some(p) => match save_printer(p) {
                    Ok(()) => (200, json!({ "printer": with_file(p.clone(), true) })),
                    Err(_) => (500, json!({ "error": "Couldn't save the printer on this computer. Check free disk space." })),
                },
            }
        }
        ("POST", ["api", "printers", "by-address"]) => {
            // USB printers come from the scan; there's no address to add them by.
            if req["host"].as_str().is_some_and(|h| h.trim().eq_ignore_ascii_case("usb")) {
                return fail(422, USB_SETTINGS);
            }
            let Ok(ip) = req["host"].as_str().unwrap_or("").trim().parse::<std::net::Ipv4Addr>() else {
                return (422, json!({ "errors": { "host": "Enter four numbers with dots between them, like 192.168.1.50." } }));
            };
            let host = ip.to_string();
            // Already saved under its network name: open that one instead of a second copy.
            if let Some(p) = saved_printers().into_iter().find(|p| p["host"] == host.as_str()) {
                return (200, json!({ "printer": p }));
            }
            let page = Printer::new(&host).send("GET", STATUS_PAGE, "").map(|r| r.body).unwrap_or_default();
            match printer_from_page(&host, &page) {
                None => (404, json!({ "error": format!("No Brother printer answered at {host}. Check the address on the printer: Menu → Network → WLAN → WLAN Status.") })),
                Some(p) => match save_printer(&p) {
                    Ok(()) => (200, json!({ "printer": with_file(p, true) })),
                    Err(_) => (500, json!({ "error": "Couldn't save the printer on this computer. Check free disk space." })),
                },
            }
        }
        ("DELETE", ["api", "printers", id]) if valid_id(id) => {
            let _ = std::fs::remove_file(printer_file(id));
            (200, json!({ "ok": true }))
        }
        ("POST", ["api", "printers", id, action @ ("pages" | "page" | "page-save")]) => {
            let Some(mut p) = load_printer(id).map(locate).filter(|p| p["supported"] == json!(true)) else {
                return (404, json!({ "error": "This printer isn't saved on this computer, or isn't a Brother printer." }));
            };
            if usb_key(&p).is_some() {
                return fail(422, USB_SETTINGS);
            }
            settings_action(&mut p, action, &req)
        }
        ("GET", ["api", "printers", id, "jobs"]) => match load_printer(id) {
            Some(p) => (200, activity(&p)),
            None => (404, json!({ "error": "This printer isn't saved on this computer. Add it again." })),
        },
        (_, ["api", "printers", id, action @ ("scan-options" | "scan" | "save-to" | "batch" | "copy")]) => {
            let Some(mut p) = load_printer(id).map(locate).filter(|p| p["supported"] == json!(true)) else {
                return (404, json!({ "error": "This printer isn't saved on this computer, or isn't a Brother printer." }));
            };
            let result = match (method, *action) {
                ("GET", "scan-options") => scan_options(&mut p, false).map(|v| (200, v)),
                ("POST", "scan-options") => scan_options(&mut p, true).map(|v| (200, v)),
                ("POST", "scan") => scan_and_read(&mut p, &req),
                ("POST", "copy") => scan_and_print(&mut p, &req),
                ("POST", "batch") => batch_action(&p, &req),
                ("GET", "batch") => Ok((200, batch_list(&p))),
                ("GET", "save-to") => Ok((200, save_to_view(&save_to_of(&p)))),
                ("POST", "save-to") => match resolve_save_to(req["target"].as_str().unwrap_or("")) {
                    Ok(t) => {
                        p["save_to"] = t.clone();
                        let _ = save_printer(&p);
                        Ok((200, save_to_view(&t)))
                    }
                    Err(msg) => Ok((422, json!({ "errors": { "target": msg } }))),
                },
                _ => Ok((404, json!({ "error": "Not found" }))),
            };
            result.unwrap_or_else(|e| e)
        }
        (_, ["api", "printers", id, action]) => {
            let Some(mut p) = load_printer(id).map(locate) else {
                return (404, json!({ "error": "This printer isn't saved on this computer. Add it again." }));
            };
            if p["supported"] != json!(true) {
                return (422, json!({ "error": "Status and settings only work with Brother printers for now." }));
            }
            if let Some(key) = usb_key(&p) {
                return match (method, *action) {
                    ("GET", "status") => usb_status_of(key).map_or_else(|e| e, |v| (200, v)),
                    ("POST", "settings" | "wifi" | "network") => fail(422, USB_SETTINGS),
                    _ => (404, json!({ "error": "Not found" })),
                };
            }
            let host = p["host"].as_str().unwrap_or("").to_string();
            let (code, mut v) = printer_action(&host, method, action, body);
            if *action == "network" && code == 200 && req["method"] == "static" {
                p["host"] = json!(req["ip"].as_str().unwrap_or("").trim());
                let _ = save_printer(&p);
                v["host"] = p["host"].clone();
            }
            (code, v)
        }
        _ => (404, json!({ "error": "Not found" })),
    }
}

pub(crate) fn lan_ip(towards: &str) -> Option<String> {
    let target = (towards, 80).to_socket_addrs().ok()?.next()?;
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect(target).ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

/// Runs the web app on `port` until the process is stopped.
pub(crate) fn serve(port: u16) {
    let server = tiny_http::Server::http(("0.0.0.0", port)).unwrap_or_else(|e| {
        eprintln!("Can't listen on port {port}: {e}");
        std::process::exit(1);
    });
    let here = lan_ip("8.8.8.8").unwrap_or_else(|| "this-computer".into());
    println!(
        "Printer Control Center\nOpen on your phone: http://{here}:{port}\nSaved printers: {}\nCtrl+C to stop.",
        printers_dir().display()
    );

    // One thread per request, so a 50-second scan doesn't hold up status checks.
    // ponytail: unbounded threads; fine for one household, add a pool if it's ever shared.
    let app = std::sync::Arc::new(std::sync::Mutex::new(App::default()));
    for rq in server.incoming_requests() {
        let app = app.clone();
        std::thread::spawn(move || handle(rq, &app));
    }
}

/// What an API call answers: JSON, the page itself, or a file to show inline.
pub(crate) enum Out {
    Json(ApiReply),
    Page,
    File(String, &'static str, Vec<u8>),
}

/// Every request the server takes, by method, path (with its query) and raw body.
/// The HTTP server and the in-process CLI both call this, so they can't drift.
pub(crate) fn dispatch(app: &std::sync::Mutex<App>, method: &str, target: &str, body: &[u8]) -> Out {
    let (url, query) = target.split_once('?').unwrap_or((target, ""));
    match (method, url) {
        ("GET", "/") => Out::Page,
        ("POST", "/api/ocr") => {
            let q = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('=')).map(|v| v.replace("%2B", "+").replace("%2b", "+"));
            let lang = q("lang").unwrap_or("tha+eng".into());
            let format = q("formats").or_else(|| q("format")).unwrap_or("pdf".into()).replace("%2C", ",").replace("%2c", ",");
            Out::Json(ocr(body, &lang, &format, q("printer").as_deref(), q("auto_rotate").as_deref() != Some("0")))
        }
        ("POST", u) if u.starts_with("/api/printers/") && u.ends_with("/print") => {
            let id = u.trim_start_matches("/api/printers/").trim_end_matches("/print");
            Out::Json(match load_printer(id).map(locate).filter(|p| p["supported"] == json!(true)) {
                Some(p) => print_job(&p, body, query),
                None => (404, json!({ "error": "This printer isn't saved on this computer, or isn't a Brother printer." })),
            })
        }
        // Files are only previewed on the page (they're already in Save to), so all show inline.
        ("GET", u) if u.starts_with("/api/batch/") || u.starts_with("/api/ocr/") => {
            let (file, gone) = if u.starts_with("/api/batch/") {
                (batch_file(u), "That file is gone. Finish the batch again.")
            } else {
                (ocr_file(u), "That file is gone. Scan or read the page again.")
            };
            match file {
                Some((name, kind, data)) => Out::File(name, kind, data),
                None => Out::Json((404, json!({ "error": gone }))),
            }
        }
        _ => Out::Json(route(app, method, url, &String::from_utf8_lossy(body))),
    }
}

pub(crate) fn handle(mut rq: tiny_http::Request, app: &std::sync::Mutex<App>) {
    let client = rq.remote_addr().map(|a| a.ip().to_string()).unwrap_or_default();
    CLIENT.with(|c| *c.borrow_mut() = client);
    let method = rq.method().as_str().to_string();
    let target = rq.url().to_string();
    let mut body = Vec::new();
    let _ = rq.as_reader().take(OCR_LIMIT as u64 + 1).read_to_end(&mut body);
    let header = |k: &str, v: &str| tiny_http::Header::from_bytes(k, v).unwrap();
    let resp = match dispatch(app, &method, &target, &body) {
        Out::Page => tiny_http::Response::from_data(PAGE).with_header(header("Content-Type", "text/html; charset=utf-8")),
        Out::File(name, kind, data) => tiny_http::Response::from_data(data)
            .with_header(header("Content-Type", kind))
            .with_header(header("Content-Disposition", &format!("inline; filename=\"{name}\""))),
        Out::Json((code, v)) => {
            tiny_http::Response::from_data(v.to_string()).with_status_code(code).with_header(header("Content-Type", "application/json"))
        }
    };
    let _ = rq.respond(resp.with_header(header("Cache-Control", "no-store")));
}
