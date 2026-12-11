use super::*;

const WIFI: &str = r#"<form method="post" action="wireless.html">
    <input type="hidden" name="pageid" value="261" />
    <select name="B43e"><option value="1" selected="selected">Infrastructure</option><option value="2">Ad-hoc</option></select>
    <input type="text" name="B4aa" value="Home&#32;Net" />
    <select name="B43f"><option value="1">Open</option><option value="3" selected="selected">WPA</option></select>
    <input type="radio" name="B4b2" value="1" checked="checked" disabled="disabled" />
    <input type="password" name="B4c4" value="***" />
    <input type="submit" value="Submit" /></form>"#;

#[test]
fn reads_forms_like_a_browser() {
    let f = form_with(WIFI, WIFI_SSID).unwrap();
    assert_eq!(f.action, "wireless.html");
    assert_eq!(f.fields["B4aa"], "Home Net");
    assert_eq!(f.fields["B43e"], "1");
    assert_eq!(f.fields["B43f"], "3");
    assert!(!f.fields.contains_key("B4b2"), "disabled fields are not sent");
    assert_eq!(f.passwords, vec!["B4c4"]);
    assert_eq!(urlencode(&BTreeMap::from([("a b".into(), "x&y=1".into())])), "a+b=x%26y%3D1");
}

#[test]
fn reads_status() {
    let page = r#"<span class="moni moniError">No Paper        </span>
        <img src="black.gif" class="tonerremain" height="28" />"#;
    let v = parse_status(page);
    assert_eq!((v["lcd"].as_str(), v["level"].as_str(), v["toner"].as_u64()), (Some("No Paper"), Some("error"), Some(50)));
}

#[test]
fn adds_a_brother_printer_from_its_status_page() {
    let p = printer_from_page("192.168.1.50", "<title>Brother DCP-1610W series</title><h1>DCP-1610W series</h1>").unwrap();
    assert_eq!((p["id"].as_str(), p["model"].as_str(), p["series"].as_str()), (Some("ip-192-168-1-50"), Some("DCP-1610W"), Some("DCP")));
    assert_eq!((p["name"].as_str(), p["brand"].as_str(), p["supported"].as_bool()), (Some("Brother DCP-1610W series"), Some("Brother"), Some(true)));
    let h1_only = printer_from_page("10.0.0.7", "<title></title><h1>HL-L2350DW series</h1> Brother").unwrap();
    assert_eq!((h1_only["id"].as_str(), h1_only["series"].as_str()), (Some("ip-10-0-0-7"), Some("HL")));
    assert!(printer_from_page("10.0.0.8", "<title>Router</title>").is_none(), "not a Brother page");
}

#[test]
fn checks_network_settings() {
    assert!(validate_network("static", "192.168.1.50", "255.255.255.0", "192.168.1.1").is_empty());
    assert!(validate_network("dhcp", "", "", "").is_empty());
    assert!(validate_network("static", "192.168.1.255", "255.255.255.0", "192.168.1.1").contains_key("ip"));
    assert!(validate_network("static", "192.168.1.50", "255.0.255.0", "192.168.1.1").contains_key("mask"));
    assert!(validate_network("static", "192.168.1.50", "255.255.255.0", "192.168.2.1").contains_key("gateway"));
    assert!(validate_network("static", "192.168.1.50", "255.255.255.0", "192.168.1.50").contains_key("gateway"));
    assert!(validate_network("bootp", "", "", "").contains_key("method"));
}

#[test]
fn rejects_bad_ocr_input_before_running_tools() {
    assert_eq!(ocr(&[], "eng", "pdf", None, true).0, 422);
    assert_eq!(ocr(b"x", "fra", "pdf", None, true).0, 422);
    assert_eq!(ocr(&vec![0; OCR_LIMIT + 1], "eng", "pdf", None, true).0, 413);
    assert!(ocr_file("/api/ocr/../../etc/passwd.pdf").is_none(), "only numeric ids");
    assert!(ocr_file("/api/ocr/1.sh").is_none(), "only known formats");
}

/// A printer's mDNS reply: PTR, SRV, TXT and an A record whose name is a
/// compression pointer back to the SRV target, like real replies.
fn mdns_reply() -> Vec<u8> {
    let name = |s: &str| {
        let mut v: Vec<u8> = s.split('.').flat_map(|l| [&[l.len() as u8][..], l.as_bytes()].concat()).collect();
        v.push(0);
        v
    };
    let rr = |owner: Vec<u8>, kind: u16, data: Vec<u8>| {
        [owner, kind.to_be_bytes().to_vec(), vec![0x80, 1, 0, 0, 0, 120], (data.len() as u16).to_be_bytes().to_vec(), data].concat()
    };
    let inst = "Brother DCP-1610W series._pdl-datastream._tcp.local";
    let mut pkt = vec![0, 0, 0x84, 0, 0, 0, 0, 3, 0, 0, 0, 1];
    pkt.extend(rr(name("_pdl-datastream._tcp.local"), 12, name(inst)));
    let srv_target_at = pkt.len() + name(inst).len() + 10 + 6;
    pkt.extend(rr(name(inst), 33, [vec![0, 0, 0, 0, 0x23, 0x8c], name("BRN000000000000.local")].concat()));
    let txt: Vec<u8> = ["ty=Brother DCP-1610W series", "usb_MFG=Brother", "usb_MDL=DCP-1610W series"]
        .iter()
        .flat_map(|s| [&[s.len() as u8][..], s.as_bytes()].concat())
        .collect();
    pkt.extend(rr(name(inst), 16, txt));
    let ptr = vec![0xC0 | (srv_target_at >> 8) as u8, srv_target_at as u8];
    pkt.extend(rr(ptr, 1, vec![192, 168, 1, 50]));
    pkt
}

#[test]
fn finds_printers_in_mdns_replies() {
    let mut m = Mdns::default();
    parse_mdns(&mdns_reply(), &mut m).unwrap();
    let found = printers_from(&m);
    assert_eq!(found.len(), 1);
    let p = &found[0];
    assert_eq!(
        (p["id"].as_str(), p["brand"].as_str(), p["model"].as_str(), p["series"].as_str(), p["host"].as_str()),
        (Some("brn000000000000"), Some("Brother"), Some("DCP-1610W"), Some("DCP"), Some("192.168.1.50"))
    );
    assert_eq!(p["supported"], true);
    assert!(parse_mdns(&mdns_reply()[..40], &mut Mdns::default()).is_none(), "truncated packets are ignored");
    assert!(!valid_id("../etc") && !valid_id("") && valid_id("BRN000000000000"));
}

#[test]
fn builds_tables_from_tesseract_words() {
    let h = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n";
    let w = |line: u32, left: u32, width: u32, text: &str| format!("5\t1\t1\t1\t{line}\t1\t{left}\t0\t{width}\t20\t90\t{text}\n");
    // line 1: "Item  Qty" with a wide gap; line 2: two words close together, then a far one
    let tsv = [h.to_string(), w(1, 0, 40, "Item"), w(1, 200, 30, "Qty"), w(2, 0, 30, "Blue"), w(2, 38, 30, "pen"), w(2, 200, 10, "3")].concat();
    assert_eq!(table_from_tsv(&tsv), vec![vec!["Item", "Qty"], vec!["Blue pen", "3"]]);
    assert_eq!(csv_cell("a,b"), "\"a,b\"");
    assert_eq!(csv_cell("say \"hi\""), "\"say \"\"hi\"\"\"");
    assert_eq!(csv_cell("plain"), "plain");
}

#[test]
fn save_to_accepts_only_home_folders_and_drive_links() {
    assert_eq!(drive_folder_id("https://drive.google.com/drive/folders/1AbCdEfGhIjKlMnOp?usp=sharing").as_deref(), Some("1AbCdEfGhIjKlMnOp"));
    assert_eq!(drive_folder_id("https://drive.google.com/drive/u/0/folders/1AbCdEfGhIjK").as_deref(), Some("1AbCdEfGhIjK"));
    assert!(drive_folder_id("https://evil.example/drive/folders/1AbCdEfGhIjK").is_none());
    assert!(resolve_save_to("/etc").is_err());
    assert!(resolve_save_to("~/../../etc").is_err());
    assert!(resolve_save_to("https://example.com/x").is_err());
    assert!(resolve_save_to("relative/path").is_err());
}

#[test]
fn builds_forms_from_any_settings_page() {
    let page = r#"<form action="/general/status.html"><input type="password" name="B4d4"/><input type="hidden" name="loginurl" value="/general/status.html"/></form>
        <form action="/general/status.html">Logout<input type="hidden" name="B4d5"/><input type="submit"/></form>
        <div id="pageTitle"><h2>Copy</h2></div>
        <form method="post" action="/copy/copy.html"><input type="hidden" name="pageid" value="63"/>
        <dl><dt>Quality</dt><dd><select name="B25"><option value="0" selected="selected">Auto</option><option value="1">Text</option></select></dd>
        <dt>ID&#32;Copy</dt><dt><span>Brightness</span></dt><dd><select name="B2a"><option value="2">0</option><option value="3" selected="selected">+1</option></select></dd></dl>
        <table><tr><th><label><input type="checkbox" name="B465" value="1" checked="checked"/>Web Server</label></th></tr>
        <tr><th><label><input type="checkbox" name="B469" value="1"/>LPD</label></th></tr></table>
        <dl><dt>Mode</dt><dd><input type="radio" name="B514" value="1"/>Continue<input type="radio" name="B514" value="2" checked="checked"/>Stop</dd>
        <dt>Contact</dt><dd><input type="text" name="B42c" maxlength="255" value="Desk 2"/></dd></dl>
        <input type="submit" value="Submit"/></form>"#;
    assert_eq!(page_title(page), "Copy");
    let groups = page_fields(page);
    let all: Vec<&Value> = groups.iter().flat_map(|g| g["fields"].as_array().unwrap()).collect();
    let f = |n: &str| all.iter().find(|f| f["name"] == n).copied().unwrap();
    assert_eq!((f("B25")["label"].as_str(), f("B25")["value"].as_str()), (Some("Quality"), Some("0")));
    assert_eq!(f("B2a")["label"], "Brightness");
    assert!(groups.iter().any(|g| g["title"] == "ID Copy"), "sub-labels sit under their group");
    assert_eq!((f("B465")["label"].as_str(), f("B465")["checked"].as_bool()), (Some("Web Server"), Some(true)));
    assert!(f("B465")["locked"].is_string() && f("B469")["locked"].is_null());
    assert_eq!(f("B514")["value"], "2");
    assert_eq!(f("B514")["options"][0]["label"], "Continue");
    assert_eq!((f("B42c")["value"].as_str(), f("B42c")["max_length"].as_u64()), (Some("Desk 2"), Some(255)));
    assert!(all.iter().all(|f| f["name"] != "pageid" && f["name"] != "B4d4"), "hidden fields and the login box stay out");
}

#[test]
fn reads_supplies_from_the_maintenance_page() {
    let page = "<h3>Remaining&#32;Life</h3><dl><dt>Drum&#32;Unit*</dt><dd>6418<span>pages</span></dd>\
        <dt>(%&#32;of&#32;Life&#32;Remaining)</dt><dd>(65.00%)</dd><dt>Toner**</dt><dd>(20.00%)</dd></dl>\
        <h3>Device&#32;Status</h3><dl><dt>Page&#32;Counter</dt><dd>3582</dd></dl>";
    let m = maintenance(page);
    assert_eq!(m["supplies"], json!([{ "name": "Drum Unit", "percent": 65.0 }, { "name": "Toner", "percent": 20.0 }]));
    assert_eq!(m["sections"][0]["rows"][0]["value"], "6418 pages");
    assert_eq!(m["sections"][1]["title"], "Device Status");
}

#[test]
fn reads_one_or_many_output_formats() {
    assert_eq!(wanted_formats(&json!(["pdf", "xlsx", "pdf"])).unwrap(), ["pdf", "xlsx"]);
    assert_eq!(wanted_formats(&json!("png, csv")).unwrap(), ["png", "csv"]);
    assert_eq!(wanted_formats(&Value::Null).unwrap(), ["pdf"]);
    assert!(wanted_formats(&json!(["pdf", "exe"])).is_err());
}

#[test]
fn tells_an_unswapped_sheet_from_a_new_one() {
    let page: Vec<u8> = (0..128 * 128).map(|i| if i % 7 == 0 { 0 } else { 255 }).collect();
    let mut noisy = page.clone();
    noisy.iter_mut().step_by(3).for_each(|p| *p = p.saturating_sub(10));
    assert!(same_sheet(&page, &noisy), "scanner noise is the same sheet");
    let mut other = page.clone();
    other[..400].iter_mut().for_each(|p| *p = 255 - *p);
    assert!(!same_sheet(&page, &other), "a different sheet is new");
    assert!(batch_dir("../x").is_none() && batch_dir("b12a").is_none());
    assert!(batch_file("/api/batch/b1/../../x.pdf").is_none());
}

#[test]
fn stops_a_scan_only_when_asked() {
    let key = format!("b-stop-{}", std::process::id());
    let mut out = Stoppable { out: Vec::new(), key: Some(key.clone()) };
    out.write_all(b"page data").unwrap();
    ask_stop(&key);
    assert!(out.write_all(b"more").is_err(), "the write fails at once, never retried forever");
    let mut other = Stoppable { out: Vec::new(), key: None };
    assert!(other.write_all(b"single scans can't be stopped").is_ok());
    assert!(clear_stop(&key) && !clear_stop(&key), "cleared once");
    assert!(out.write_all(b"after").is_ok());
    assert_eq!(out.out, b"page dataafter");
}

#[test]
fn lists_background_batches_by_state() {
    let printer = json!({ "id": format!("test-{}", std::process::id()) });
    let state_of = |bid: &str| {
        batch_list(&printer)["batches"].as_array().unwrap().iter().find(|b| b["batch"] == bid).map(|b| b["state"].as_str().unwrap().to_string())
    };
    let make = |n: u64, meta: Value| {
        let bid = format!("b{}{n}", std::process::id());
        let dir = batch_root().join(&bid);
        std::fs::create_dir_all(&dir).unwrap();
        save_batch_meta(&dir, &with_fields(json!({ "printer": printer["id"], "pages": [1] }), meta));
        bid
    };
    let open = make(1, json!({}));
    let interrupted = make(2, json!({ "finishing": true }));
    let saved = make(3, json!({ "finishing": true, "result": { "files": [] } }));
    let failed = make(4, json!({ "finishing": true, "error": "no disk" }));
    assert_eq!(state_of(&open).as_deref(), Some("open"));
    assert_eq!(state_of(&interrupted).as_deref(), Some("interrupted"), "finishing, but nothing runs it after a restart");
    assert_eq!(state_of(&saved).as_deref(), Some("saved"));
    assert_eq!(state_of(&failed).as_deref(), Some("failed"));
    let guard = Busy::take(&interrupted).unwrap();
    assert!(Busy::take(&interrupted).is_none(), "one saver per batch");
    assert_eq!(state_of(&interrupted).as_deref(), Some("saving"));
    drop(guard);
    assert!(batch_list(&json!({ "id": "someone-else" }))["batches"].as_array().unwrap().iter().all(|b| b["batch"] != open));
    for bid in [open, interrupted, saved, failed] {
        let _ = std::fs::remove_dir_all(batch_root().join(bid));
    }
}

#[test]
fn serves_a_batch_pages_output_files_only() {
    let bid = format!("b9{}", std::process::id());
    let dir = batch_root().join(&bid);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["1.xlsx", "1.jpeg", "1.jpg", "1.jpe", "1.pgm", "1.saved.json", "combined.pdf"] {
        std::fs::write(dir.join(name), "x").unwrap();
    }
    let get = |name: &str| batch_file(&format!("/api/batch/{bid}/{name}")).map(|(_, kind, _)| kind);
    assert_eq!(get("1.xlsx"), Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"));
    assert_eq!(get("1.jpeg"), Some("image/jpeg"));
    assert_eq!(get("1.jpg"), Some("image/jpeg"), "the preview");
    assert_eq!(get("combined.pdf"), Some("application/pdf"));
    for raw in ["1.jpe", "1.pgm", "1.saved.json", "x.xlsx"] {
        assert_eq!(get(raw), None, "{raw} is not an output file");
    }
    assert!(page_files(&dir, 1).is_empty() && !page_done(&dir, 1), "unreadable saved.json is no files");
    std::fs::write(dir.join("1.saved.json"), r#"[{"format":"xlsx"},{"format":"pdf"}]"#).unwrap();
    std::fs::write(dir.join("1.done"), "").unwrap();
    assert_eq!(page_files(&dir, 1).len(), 2);
    std::fs::write(dir.join("1.tsv"), "level\n").unwrap();
    assert_eq!(get("1.table"), Some("application/json"), "XLSX and CSV preview as rows");
    assert!(page_done(&dir, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn waits_out_a_busy_scanner_but_not_other_errors() {
    use brother_netscan::ScanError;
    let mut calls = 0;
    let r = patiently(|| {
        calls += 1;
        if calls < 3 { Err(ScanError::Busy("-NG 401".into())) } else { Ok(calls) }
    });
    assert_eq!(r.ok(), Some(3), "busy twice, then scans");
    let mut calls = 0;
    let r: Result<(), _> = patiently(|| {
        calls += 1;
        Err(ScanError::Protocol("bad".into()))
    });
    assert!(r.is_err() && calls == 1, "other errors aren't retried");
}

#[test]
fn lists_running_jobs_until_they_end() {
    let host = "192.0.2.77";
    CLIENT.with(|c| *c.borrow_mut() = "192.0.2.5".into());
    let job = begin_job(host, "Scanning a page");
    let listed = || JOBS.lock().unwrap().iter().filter(|j| j.host == host).map(|j| (j.kind, j.from.clone())).collect::<Vec<_>>();
    assert_eq!(listed(), vec![("Scanning a page", "192.0.2.5".to_string())]);
    drop(job);
    assert!(listed().is_empty(), "a finished job is gone");
}

#[test]
fn finds_the_serial_on_the_maintenance_page() {
    let m = json!({ "sections": [{ "title": "Node Information", "rows": [
        { "label": "Model Name", "value": "Brother DCP-1610W series" },
        { "label": "Serial no.", "value": " TEST0000SERIAL " } ] }] });
    assert_eq!(serial_of(&m).as_deref(), Some("TEST0000SERIAL"));
    assert_eq!(serial_of(&json!({ "sections": [] })), None);
    // Same hash the USB side uses, so the two connections match.
    assert_eq!(brother_netscan::usb::key_of("TEST0000SERIAL").len(), 12);
}

#[test]
fn checks_print_files_and_names() {
    assert_eq!(print_kind(b"%PDF-1.7"), Some("pdf"));
    assert_eq!(print_kind(&[0xff, 0xd8, 0xff, 0xe0]), Some("jpg"));
    assert_eq!(print_kind(b"\x89PNG\r\n"), Some("png"));
    assert_eq!(print_kind(b"\0\0\0\x18ftypheic"), Some("heic"));
    assert_eq!(print_kind("ใบสั่งซื้อ PO\n".as_bytes()), Some("txt"));
    assert_eq!(print_kind(b"\0\x01\x02"), None);
    assert_eq!(percent_decode("%E0%B8%9A+PO.pdf"), "บ PO.pdf");
    assert_eq!(percent_decode("100%"), "100%");
}

#[test]
fn maps_usb_status_from_pjl_and_the_port() {
    use brother_netscan::usb::PortStatus;
    let ready = PortStatus(0x18);
    let st = usb_status("@PJL INFO STATUS\r\nCODE=10209\r\nDISPLAY=\"Toner Low\"\r\nONLINE=TRUE", "@PJL INFO PAGECOUNT\r\nPAGECOUNT=3591", Some(ready));
    assert_eq!((st["lcd"].as_str(), st["level"].as_str(), st["page_count"].as_u64()), (Some("Toner Low"), Some("warning"), Some(3591)));
    assert_eq!(st["maintenance"][0]["rows"][0], json!({ "label": "Page Counter", "value": "3591" }));
    assert!(st["supplies"].as_array().unwrap().is_empty() && st["supplies_note"].is_string());
    assert_eq!(usb_level(Some(10001), Some(ready)), "ok");
    assert_eq!(usb_level(Some(10006), None), "ok");
    assert_eq!(usb_level(Some(10301), Some(ready)), "warning");
    assert_eq!(usb_level(Some(35078), Some(ready)), "warning");
    assert_eq!(usb_level(Some(41000), Some(ready)), "error");
    assert_eq!(usb_level(Some(10001), Some(PortStatus(0x38))), "error", "paper empty");
    assert_eq!(usb_level(Some(10001), Some(PortStatus(0x10))), "error", "error bit");
    assert_eq!(usb_level(None, Some(ready)), "unknown");
    let silent = usb_status("", "", None);
    assert_eq!((silent["level"].as_str(), silent["page_count"].is_null()), (Some("unknown"), true));
}

#[test]
fn saves_usb_printers_by_key() {
    let p = usb_entry("DCP-1610W series", "0a1b2c3d4e5f");
    assert_eq!(
        (p["id"].as_str(), p["name"].as_str(), p["model"].as_str(), p["series"].as_str(), p["host"].as_str()),
        (Some("usb-0a1b2c3d4e5f"), Some("Brother DCP-1610W series"), Some("DCP-1610W"), Some("DCP"), Some("usb"))
    );
    assert!(valid_id(p["id"].as_str().unwrap()));
    assert_eq!((p["transport"].as_str(), p["supported"].as_bool()), (Some("usb"), Some(true)));
    assert_eq!(usb_key(&p), Some("0a1b2c3d4e5f"));
    assert_eq!(job_key(&p), "usb-0a1b2c3d4e5f");
    assert_eq!(usb_key(&json!({ "host": "192.0.2.10", "usb_key": "x" })), None, "network printers aren't USB");
    assert_eq!(usb_entry("Brother HL-L2350DW", "k")["series"], "HL");
}

#[test]
fn checks_wifi_settings() {
    assert!(validate_wifi("Home", "longenough").is_empty());
    assert!(validate_wifi("", "longenough").contains_key("ssid"));
    assert!(validate_wifi("Home", "short").contains_key("passphrase"));
    assert!(validate_wifi("Home", &"a".repeat(64)).is_empty(), "64 hex digits is a raw key");
}

#[test]
fn locate_keeps_printers_it_cannot_find_again() {
    let usb = json!({ "id": "usb-x", "host": "usb", "usb_key": "k" });
    assert_eq!(locate(usb.clone()), usb, "USB printers aren't looked up on the network");
    let gone = json!({ "id": "brn-not-on-this-network", "host": "192.0.2.10" });
    assert!(!answers("192.0.2.10"), "TEST-NET addresses never answer");
    assert_eq!(locate(gone.clone()), gone, "no mDNS match leaves the saved address alone");
}
