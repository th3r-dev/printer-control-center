//! Scanning, reading text (OCR) and the files a scan is saved as.

use crate::*;

pub(crate) const OCR_LIMIT: usize = 25 * 1024 * 1024;
pub(crate) const OCR_LANGS: [&str; 3] = ["tha+eng", "eng", "tha"];

pub(crate) fn ocr_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("pcc-ocr")
}

pub(crate) type ApiReply = (u16, Value);

pub(crate) fn fail(code: u16, msg: &str) -> ApiReply {
    (code, json!({ "error": msg }))
}

/// A fresh working folder for one OCR run, and the run's id. Each run gets its
/// own folder so runs can overlap; folders older than an hour are removed.
pub(crate) fn new_ocr_job() -> Result<(std::path::PathBuf, u64), ApiReply> {
    let root = ocr_dir();
    for old in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let stale = old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(3600));
        if stale {
            let _ = std::fs::remove_dir_all(old.path());
        }
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let id = now * 100 + NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 100;
    let dir = root.join(id.to_string());
    std::fs::create_dir_all(&dir)
        .map(|_| (dir, id))
        .map_err(|_| fail(500, "Couldn't save the file on this computer. Check free disk space."))
}

/// Tesseract on one image: writes `<out>.txt`, `<out>.pdf` and `<out>.tsv` (word boxes),
/// returns the text.
/// `dpi` is the image's real resolution when known; scans from the scanner are PGM,
/// which carries none, and Tesseract would otherwise guess.
pub(crate) fn tesseract(image: &std::path::Path, out: &std::path::Path, lang: &str, dpi: Option<u32>) -> Result<String, ApiReply> {
    let mut cmd = std::process::Command::new("tesseract");
    cmd.arg(image).arg(out).args(["-l", lang]);
    if let Some(dpi) = dpi {
        cmd.args(["--dpi", &dpi.to_string()]);
    }
    match cmd.args(["txt", "pdf", "tsv"]).output() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Err(fail(503, "Tesseract isn't installed. On a Mac: brew install tesseract tesseract-lang. On Debian: apt install tesseract-ocr tesseract-ocr-tha."))
        }
        Err(_) => Err(fail(500, "Tesseract couldn't start.")),
        Ok(o) if !o.status.success() => Err(fail(422, "Couldn't read text from that page. Try a sharper scan.")),
        Ok(_) => Ok(std::fs::read_to_string(out.with_extension("txt")).unwrap_or_default().trim().to_string()),
    }
}

/// An uploaded page in, text and a searchable PDF out. `image::convert` (sips on
/// macOS) turns JPEG, PNG, HEIC, TIFF or a PDF's first page into a PNG;
/// Tesseract reads that.
pub(crate) fn ocr(file: &[u8], lang: &str, formats: &str, printer: Option<&str>, auto_rotate: bool) -> ApiReply {
    if file.is_empty() {
        return fail(422, "Choose a scanned page first.");
    }
    if file.len() > OCR_LIMIT {
        return fail(413, "That file is over 25 MB. Scan at a lower resolution.");
    }
    if !OCR_LANGS.contains(&lang) {
        return fail(422, "Choose Thai and English, English, or Thai.");
    }
    let run = || -> Result<ApiReply, ApiReply> {
        let (dir, id) = new_ocr_job()?;
        let (input, page) = (dir.join("upload"), dir.join("page.png"));
        std::fs::write(&input, file).map_err(|_| fail(500, "Couldn't save the file on this computer. Check free disk space."))?;
        if !image::convert(&input, &page, &image::Edit::default()) {
            return Err(fail(422, "Couldn't open that file. Use a JPEG, PNG, HEIC, TIFF or PDF."));
        }
        let formats = wanted_formats(&json!(formats))?;
        let (page, turned) = upright(&page, lang, auto_rotate);
        let text = tesseract(&page, &dir.join(id.to_string()), lang, None)?;
        let preview = make_preview(&page, &dir.join(format!("{id}.jpg")), 1400).then(|| format!("/api/ocr/{id}.jpg"));
        let dest = printer.and_then(load_printer).map_or_else(default_save_to, |p| save_to_of(&p));
        let saved = deliver(&formats, &page, &dir, id, None, &dest)?;
        Ok((200, with_fields(json!({ "text": text, "pdf": format!("/api/ocr/{id}.pdf"), "preview": preview, "rotated": turned }), saved)))
    };
    run().unwrap_or_else(|e| e)
}

// --- scanning from the printer ------------------------------------------------

/// The scanner answers "busy" for a few seconds after any scan connection ends
/// (the previous page, a status check, another computer). Retries busy answers
/// for up to 30 s before giving up; every other error returns at once.
pub(crate) fn patiently<T>(mut f: impl FnMut() -> Result<T, brother_netscan::ScanError>) -> Result<T, brother_netscan::ScanError> {
    let start = std::time::Instant::now();
    loop {
        match f() {
            Err(brother_netscan::ScanError::Busy(_)) if start.elapsed() < Duration::from_secs(30) => std::thread::sleep(Duration::from_secs(2)),
            other => return other,
        }
    }
}

/// The USB key to scan and print through: a USB printer's own, or a network
/// printer's when the same printer is also plugged in by cable. Big scans then stay
/// off 2.4 GHz Wi-Fi, which a Mac's Bluetooth shares (headphones crackle otherwise).
/// Matched by serial number: the web page's "Serial no.", hashed like the USB key.
pub(crate) fn cable(p: &Value) -> Option<String> {
    if let Some(k) = usb_key(p) {
        return Some(k.to_string());
    }
    // Serial key per address; only found keys are kept, so a printer that was
    // asleep is asked again next time.
    static KEYS: std::sync::Mutex<BTreeMap<String, String>> = std::sync::Mutex::new(BTreeMap::new());
    let host = p["host"].as_str()?.to_string();
    let known = KEYS.lock().unwrap_or_else(|e| e.into_inner()).get(&host).cloned();
    let key = match known {
        Some(k) => k,
        None => {
            let page = Printer::new(&host).page(INFO_PAGE).ok()?;
            let k = brother_netscan::usb::key_of(&serial_of(&maintenance(&page))?);
            KEYS.lock().unwrap_or_else(|e| e.into_inner()).insert(host, k.clone());
            k
        }
    };
    usb_device(&key).map(|_| key)
}

/// "Serial no." from the maintenance page's rows.
pub(crate) fn serial_of(m: &Value) -> Option<String> {
    m["sections"].as_array()?.iter().flat_map(|s| s["rows"].as_array().cloned().unwrap_or_default()).find_map(|r| {
        r["label"].as_str().filter(|l| l.to_ascii_lowercase().starts_with("serial"))?;
        r["value"].as_str().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
    })
}

/// The scanner of a saved printer, over USB when there's a cable, else the network.
pub(crate) fn scan_on(p: &Value, opts: brother_netscan::ScanOptions, out: impl Write) -> Result<brother_netscan::ScanInfo, brother_netscan::ScanError> {
    match cable(p).as_deref() {
        Some(key) => usb_device(key).ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, USB_GONE))?.scan_to(opts, out),
        None => brother_netscan::scan_to(p["host"].as_str().unwrap_or(""), opts, out),
    }
}

pub(crate) fn probe_on(p: &Value, mode: brother_netscan::Mode) -> Result<Vec<brother_netscan::Supported>, brother_netscan::ScanError> {
    match cable(p).as_deref() {
        Some(key) => usb_device(key).ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, USB_GONE))?.probe(mode),
        None => brother_netscan::probe(p["host"].as_str().unwrap_or(""), mode),
    }
}

/// Scans one page into `image`, retrying while the scanner is busy. Listed as a
/// job while it runs; a busy answer explains what else is using the printer.
pub(crate) fn scan_patiently(p: &Value, kind: &'static str, opts: brother_netscan::ScanOptions, image: &std::path::Path, stop: Option<&str>) -> Result<brother_netscan::ScanInfo, ApiReply> {
    let result = {
        let _job = begin_job(&job_key(p), kind);
        patiently(|| {
            if stop.is_some_and(stop_asked) {
                return Err(io::Error::other("stopped").into());
            }
            let file = std::fs::File::create(image)?;
            scan_on(p, opts, Stoppable { out: io::BufWriter::new(file), key: stop.map(str::to_string) })
        })
    };
    result.map_err(|e| match e {
        brother_netscan::ScanError::Busy(_) => busy_reply(p),
        e => scan_fail(e, usb_key(p).is_some()),
    })
}

/// Scans that someone asked to stop, by key (a batch id).
pub(crate) static STOPS: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

pub(crate) fn ask_stop(key: &str) {
    STOPS.lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_string());
}

pub(crate) fn stop_asked(key: &str) -> bool {
    STOPS.lock().unwrap_or_else(|e| e.into_inner()).contains(key)
}

/// Clears a stop request; true when there was one.
pub(crate) fn clear_stop(key: &str) -> bool {
    STOPS.lock().unwrap_or_else(|e| e.into_inner()).remove(key)
}

/// Passes the scan through until a stop is asked for `key`, then fails the write.
/// The scan then ends and drops the scanner connection, so the printer abandons the page.
pub(crate) struct Stoppable<W> {
    pub(crate) out: W,
    pub(crate) key: Option<String>,
}

impl<W: Write> Write for Stoppable<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // Not ErrorKind::Interrupted: write_all retries that forever.
        if self.key.as_deref().is_some_and(stop_asked) {
            return Err(io::Error::other("stopped"));
        }
        self.out.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

pub(crate) fn scan_fail(e: brother_netscan::ScanError, usb: bool) -> ApiReply {
    use brother_netscan::ScanError as E;
    match e {
        E::Io(_) if usb => fail(502, "Can't reach the scanner over USB. Check the cable and that the printer is switched on."),
        E::Busy(_) => fail(409, "The scanner stayed busy for 30 seconds. Check the printer isn't copying or scanning for someone else (press Stop/Exit on it), then try again."),
        E::UnsupportedResolution { requested, offered: (x, y) } => {
            fail(422, &format!("The scanner won't scan at {requested} dpi (it offered {x}×{y}). Choose another resolution."))
        }
        E::Io(_) => fail(502, "Can't reach the scanner. Check the printer is on and on this Wi-Fi."),
        E::DeviceStatus(code) => fail(502, &format!("The printer reported a problem (code 0x{code:02x}). Check its display.")),
        E::Protocol(_) => fail(502, "The scanner sent something unexpected. Try again."),
    }
}

/// Resolutions the printer's scanner accepts, per mode. Asked once (about 20 s,
/// the head doesn't move) and kept in the printer's file; `refresh` asks again.
pub(crate) fn scan_options(p: &mut Value, refresh: bool) -> Result<Value, ApiReply> {
    if !refresh && p["scan"].is_object() {
        return Ok(p["scan"].clone());
    }
    let list = |mode| -> Result<Value, ApiReply> {
        let found = {
            let _job = begin_job(&job_key(p), "Checking scan resolutions");
            patiently(|| probe_on(p, mode))
        };
        let found = found.map_err(|e| match e {
            brother_netscan::ScanError::Busy(_) => busy_reply(p),
            e => scan_fail(e, usb_key(p).is_some()),
        })?;
        Ok(found.iter().map(|s| json!({ "dpi": s.dpi.value(), "scanned": [s.scanned.0, s.scanned.1] })).collect())
    };
    let scan = json!({ "gray": list(brother_netscan::Mode::Gray)?, "color": list(brother_netscan::Mode::Color)? });
    p["scan"] = scan.clone();
    let _ = save_printer(p);
    Ok(scan)
}

/// Scan the page on the glass at a resolution the scanner really supports, then
/// read its text with Tesseract at that same resolution.
pub(crate) fn scan_and_read(p: &mut Value, req: &Value) -> Result<ApiReply, ApiReply> {
    use brother_netscan::{Dpi, Mode, ScanOptions};
    let lang = req["lang"].as_str().unwrap_or("tha+eng");
    if !OCR_LANGS.contains(&lang) {
        return Err(fail(422, "Choose Thai and English, English, or Thai."));
    }
    let (mode, key) = match req["mode"].as_str().unwrap_or("gray") {
        "gray" => (Mode::Gray, "gray"),
        "color" => (Mode::Color, "color"),
        _ => return Err(fail(422, "Choose gray or color.")),
    };
    let formats = wanted_formats(if req["formats"].is_null() { &req["format"] } else { &req["formats"] })?;
    let want = req["dpi"].as_u64().unwrap_or(300);
    let options = scan_options(p, false)?;
    let allowed: Vec<u64> = options[key].as_array().into_iter().flatten().filter_map(|o| o["dpi"].as_u64()).collect();
    let dpi = Some(want)
        .filter(|w| allowed.contains(w))
        .and_then(|w| w.to_string().parse::<Dpi>().ok())
        .ok_or_else(|| {
            let list = allowed.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
            (422, json!({ "errors": { "dpi": format!("This scanner accepts {list} dpi in {key}.") } }))
        })?;
    let (dir, id) = new_ocr_job()?;
    let image = dir.join(if mode == Mode::Gray { "scan.pgm" } else { "scan.jpg" });
    let info = scan_patiently(p, "Scanning a page", ScanOptions { dpi, mode }, &image, None)?;
    let (image, turned) = upright(&image, lang, req["auto_rotate"] != false);
    // Widened 1200 dpi scans have square 1200 dpi pixels, so the selected value is right.
    let text = tesseract(&image, &dir.join(id.to_string()), lang, Some(dpi.value()))?;
    let saved = deliver(&formats, &image, &dir, id, Some(dpi.value()), &save_to_of(p))?;
    let preview = make_preview(&image, &dir.join(format!("{id}.jpg")), 1400).then(|| format!("/api/ocr/{id}.jpg"));
    Ok((200, with_fields(json!({
        "text": text, "pdf": format!("/api/ocr/{id}.pdf"),
        "dpi": dpi.value(), "scanned": [info.scanned_dpi.0, info.scanned_dpi.1],
        "width": info.width, "height": info.height, "preview": preview, "rotated": turned,
    }), saved)))
}

/// A file from the latest OCR run, by its numeric id and extension.
pub(crate) fn ocr_file(url: &str) -> Option<(String, &'static str, Vec<u8>)> {
    let (id, ext) = url.strip_prefix("/api/ocr/")?.split_once('.')?;
    let id: u64 = id.parse().ok()?;
    let (kind, data) = stored(&ocr_dir().join(id.to_string()).join(id.to_string()), ext)?;
    Some((format!("scan-{id}.{ext}"), kind, data))
}

/// A run's file `<base>.<ext>`, or `<base>.table`: the line table that XLSX and CSV
/// hold, as JSON rows, so the page can preview them.
pub(crate) fn stored(base: &std::path::Path, ext: &str) -> Option<(&'static str, Vec<u8>)> {
    if ext == "table" {
        let tsv = std::fs::read_to_string(base.with_extension("tsv")).ok()?;
        return Some(("application/json", serde_json::to_vec(&table_from_tsv(&tsv)).ok()?));
    }
    Some((content_type(ext)?, std::fs::read(base.with_extension(ext)).ok()?))
}

pub(crate) fn content_type(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "pdf" => "application/pdf",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "csv" => "text/csv; charset=utf-8",
        "tsv" => "text/tab-separated-values; charset=utf-8",
        "jpeg" | "jpg" => "image/jpeg",
        "png" => "image/png",
        "heic" => "image/heic",
        "tiff" => "image/tiff",
        _ => return None,
    })
}

// --- output files and where they're saved --------------------------------------

pub(crate) const FORMATS: [&str; 8] = ["pdf", "xlsx", "csv", "tsv", "jpeg", "png", "heic", "tiff"];

/// A word Tesseract found: left edge, width, height (px) and its text.
pub(crate) type Word = (i64, i64, i64, String);

/// The read text as a table: one row per line of text (in reading order), split
/// into cells where the gap between words is wider than the line is tall.
// ponytail: gap heuristic, fine for simple tables; ruled or merged cells need real layout analysis.
pub(crate) fn table_from_tsv(tsv: &str) -> Vec<Vec<String>> {
    // level page block par line word left top width height conf text
    let mut lines: BTreeMap<[u32; 4], Vec<Word>> = BTreeMap::new();
    for row in tsv.lines().skip(1) {
        let c: Vec<&str> = row.split('\t').collect();
        if c.len() < 12 || c[0] != "5" || c[11].trim().is_empty() {
            continue;
        }
        let n = |i: usize| c[i].parse::<i64>().unwrap_or(0);
        let key = [n(1) as u32, n(2) as u32, n(3) as u32, n(4) as u32];
        lines.entry(key).or_default().push((n(6), n(8), n(9), c[11].trim().to_string()));
    }
    lines
        .into_values()
        .map(|mut words| {
            words.sort_by_key(|w| w.0);
            let height = words.iter().map(|w| w.2).max().unwrap_or(0).max(1);
            let (mut cells, mut cell, mut end) = (Vec::new(), String::new(), None::<i64>);
            for (left, width, _, text) in words {
                if let Some(e) = end {
                    let gap = left - e;
                    if gap > height {
                        cells.push(std::mem::take(&mut cell));
                    } else if gap * 4 > height {
                        cell.push(' '); // a real space; Thai words sit closer and join
                    }
                }
                cell.push_str(&text);
                end = Some(left + width);
            }
            cells.push(cell);
            cells
        })
        .collect()
}

pub(crate) fn csv_cell(c: &str) -> String {
    if c.contains([',', '"', '\n', '\r']) || c.starts_with(' ') || c.ends_with(' ') {
        format!("\"{}\"", c.replace('"', "\"\""))
    } else {
        c.to_string()
    }
}

/// Writes the chosen format from this OCR run's files into `<dir>/<id>.<format>`.
pub(crate) fn export(format: &str, image: &std::path::Path, dir: &std::path::Path, id: u64, dpi: Option<u32>) -> Result<std::path::PathBuf, ApiReply> {
    let base = dir.join(id.to_string());
    let out = base.with_extension(format);
    let rows = || table_from_tsv(&std::fs::read_to_string(base.with_extension("tsv")).unwrap_or_default());
    let disk = |_| fail(500, "Couldn't write the file on this computer. Check free disk space.");
    match format {
        // Tesseract already wrote both; the TSV is its own word data, every word with its box and confidence.
        "pdf" | "tsv" => {}
        "csv" => {
            let body: String = rows().iter().map(|r| r.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(",") + "\n").collect();
            // A UTF-8 byte-order mark so Excel shows Thai correctly.
            std::fs::write(&out, format!("\u{feff}{body}")).map_err(disk)?;
        }
        "xlsx" => {
            let mut book = rust_xlsxwriter::Workbook::new();
            let sheet = book.add_worksheet();
            for (r, row) in rows().iter().enumerate() {
                for (c, text) in row.iter().enumerate() {
                    let _ = sheet.write_string(r as u32, c as u16, text);
                }
            }
            book.save(&out).map_err(|_| fail(500, "Couldn't write the XLSX file."))?;
        }
        _ => {
            if !image::convert(image, &out, &image::Edit { dpi, ..Default::default() }) {
                return Err(fail(500, "Couldn't convert the scan to that image format."));
            }
        }
    }
    Ok(out)
}

pub(crate) fn home() -> std::path::PathBuf {
    std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| "/".into())
}

pub(crate) fn default_save_to() -> Value {
    json!({ "kind": "folder", "path": home().join("Documents/Scans").display().to_string() })
}

pub(crate) fn save_to_of(p: &Value) -> Value {
    if p["save_to"]["path"].is_string() { p["save_to"].clone() } else { default_save_to() }
}

/// How a destination reads on the page: `~/Documents/Scans`, or
/// `Google Drive · account · My Drive › Scans`.
pub(crate) fn save_to_view(t: &Value) -> Value {
    let path = t["path"].as_str().unwrap_or("");
    let home = home().display().to_string();
    let label = match t["kind"].as_str() {
        Some("drive") => {
            let cloud = format!("{home}/Library/CloudStorage/GoogleDrive-");
            let rest = path.strip_prefix(&cloud).unwrap_or(path);
            let (account, inside) = rest.split_once('/').unwrap_or((rest, ""));
            let inside = if inside.starts_with(".shortcut-targets-by-id/") {
                inside.splitn(3, '/').nth(2).unwrap_or(inside).to_string()
            } else {
                inside.to_string()
            };
            format!("Google Drive · {account} · {}", inside.replace('/', " › "))
        }
        _ => path.strip_prefix(&home).map_or(path.to_string(), |r| format!("~{r}")),
    };
    json!({ "kind": t["kind"], "path": path, "label": label, "link": t.get("link").cloned().unwrap_or(Value::Null) })
}

/// The folder id in a Google Drive folder link (`…/drive/folders/<id>` or `…/drive/u/0/folders/<id>`).
pub(crate) fn drive_folder_id(link: &str) -> Option<String> {
    if !link.starts_with("https://drive.google.com/") {
        return None;
    }
    let after = link.split("/folders/").nth(1)?;
    let id: String = after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    (id.len() >= 10).then_some(id)
}

/// Finds a Drive folder on this Mac through Google Drive for desktop: shortcuts
/// live under `.shortcut-targets-by-id/<id>/`, and every synced folder carries its
/// Drive id in the `com.google.drivefs.item-id#S` extended attribute.
pub(crate) fn find_drive_folder(id: &str) -> Option<std::path::PathBuf> {
    let mounts: Vec<_> = std::fs::read_dir(home().join("Library/CloudStorage"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("GoogleDrive-")))
        .collect();
    for m in &mounts {
        let shortcut = std::fs::read_dir(m.join(".shortcut-targets-by-id").join(id));
        if let Some(folder) = shortcut.into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.is_dir()) {
            return Some(folder);
        }
    }
    for m in &mounts {
        // ponytail: one `find | xattr` pass, 6 levels deep; deeper folders need a shortcut.
        let out = std::process::Command::new("find")
            .arg(m).args(["-maxdepth", "6", "-type", "d", "-not", "-path", "*/.*", "-exec", "xattr", "-p", "com.google.drivefs.item-id#S", "{}", "+"])
            .output();
        let Ok(out) = out else { continue };
        let hit = String::from_utf8_lossy(&out.stdout).lines().find_map(|l| l.strip_suffix(&format!(": {id}")).map(std::path::PathBuf::from));
        if hit.is_some() {
            return hit;
        }
    }
    None
}

/// Checks a "Save to" entry from the page: a folder inside the home folder
/// (created if missing), or a Google Drive folder link that's synced to this Mac.
pub(crate) fn resolve_save_to(target: &str) -> Result<Value, String> {
    let t = target.trim();
    if let Some(id) = drive_folder_id(t) {
        let path = find_drive_folder(&id).ok_or_else(|| {
            "This Google Drive folder isn't on this Mac yet. Open the link in Google Drive, choose Organize → Add shortcut → My Drive, wait a minute for Google Drive for desktop to sync, then try again.".to_string()
        })?;
        return Ok(json!({ "kind": "drive", "path": path.display().to_string(), "link": t, "id": id }));
    }
    if t.starts_with("http://") || t.starts_with("https://") {
        return Err("Only Google Drive folder links work here: they look like https://drive.google.com/drive/folders/….".into());
    }
    let home = home();
    let path = match t.strip_prefix('~') {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => std::path::PathBuf::from(t),
    };
    // Anyone on the network can open this page, so only folders inside the home folder.
    let inside = path.is_absolute()
        && path.starts_with(&home)
        && !path.components().any(|c| matches!(c, std::path::Component::ParentDir));
    if !inside {
        return Err(format!("Choose a folder inside your home folder, like ~/Documents/Scans ({}).", home.display()));
    }
    std::fs::create_dir_all(&path).map_err(|_| "Couldn't create that folder. Check the name.".to_string())?;
    let real = path.canonicalize().map_err(|_| "Couldn't open that folder.".to_string())?;
    if !real.starts_with(home.canonicalize().unwrap_or(home)) || !real.is_dir() {
        return Err("That folder points outside your home folder. Choose another.".into());
    }
    Ok(json!({ "kind": "folder", "path": real.display().to_string() }))
}

/// The formats asked for: a JSON list (`["pdf","xlsx"]`) or a comma list
/// (`pdf,xlsx`). Defaults to PDF; every entry must be a known format.
pub(crate) fn wanted_formats(v: &Value) -> Result<Vec<String>, ApiReply> {
    let list: Vec<String> = match v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_str()).map(str::to_string).collect(),
        Value::String(s) => s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
        _ => Vec::new(),
    };
    let mut out: Vec<String> = Vec::new();
    for f in if list.is_empty() { vec!["pdf".to_string()] } else { list } {
        if !FORMATS.contains(&f.as_str()) {
            return Err((422, json!({ "errors": { "formats": "Choose from PDF, XLSX, CSV, TSV, JPEG, PNG, HEIC and TIFF." } })));
        }
        if !out.contains(&f) {
            out.push(f);
        }
    }
    Ok(out)
}

/// Exports each format, then copies them into the destination under one new
/// base name, `scan-YYYYMMDD-HHMMSS[-n]`, shared by all formats; never overwrites.
pub(crate) fn deliver(formats: &[String], image: &std::path::Path, dir: &std::path::Path, id: u64, dpi: Option<u32>, dest: &Value) -> Result<Value, ApiReply> {
    let made = formats.iter().map(|f| export(f, image, dir, id, dpi).map(|path| (f, path))).collect::<Result<Vec<_>, _>>()?;
    let folder = std::path::PathBuf::from(dest["path"].as_str().unwrap_or(""));
    if dest["kind"] == "folder" {
        let _ = std::fs::create_dir_all(&folder);
    }
    if !folder.is_dir() {
        return Err(fail(409, "The Save to folder isn't there anymore. Choose it again under Save to."));
    }
    let stamp = std::process::Command::new("date").arg("+%Y%m%d-%H%M%S").output().ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.to_string());
    let base = (1..1000)
        .map(|n| if n == 1 { format!("scan-{stamp}") } else { format!("scan-{stamp}-{n}") })
        .find(|b| formats.iter().all(|f| !folder.join(format!("{b}.{f}")).exists()))
        .ok_or_else(|| fail(409, "Too many scans with the same name. Try again in a second."))?;
    let mut files = Vec::new();
    for (format, path) in made {
        let file = folder.join(format!("{base}.{format}"));
        std::fs::copy(&path, &file).map_err(|_| fail(500, "Couldn't save to that place. Check it's still there and you can write to it."))?;
        files.push(json!({ "format": format, "file": file.display().to_string(), "download": format!("/api/ocr/{id}.{format}") }));
    }
    // The first file is repeated at the top level for older pages.
    Ok(json!({
        "files": files,
        "saved_to": save_to_view(dest)["label"],
        "format": files[0]["format"], "file": files[0]["file"], "download": files[0]["download"],
    }))
}

/// A JPEG preview of a scan for the page, longest side `max` px. Returns
/// whether it was made; the scan itself is never changed.
pub(crate) fn make_preview(image: &std::path::Path, out: &std::path::Path, max: u32) -> bool {
    image::convert(image, out, &image::Edit { max: Some(max), quality: Some(70), ..Default::default() })
}

/// Mean word confidence and word count Tesseract gets reading `image` as one
/// block of text (`--psm 6`), from its TSV output.
pub(crate) fn read_confidence(image: &std::path::Path, lang: &str) -> (f64, usize) {
    let out = std::process::Command::new("tesseract").arg(image).arg("stdout").args(["-l", lang, "--psm", "6", "tsv"]).output();
    let Ok(out) = out else { return (0.0, 0) };
    let scores: Vec<f64> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1)
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            (c.len() >= 12 && !c[11].trim().is_empty()).then(|| c[10].parse::<f64>().ok()).flatten().filter(|s| *s >= 0.0)
        })
        .collect();
    let mean = if scores.is_empty() { 0.0 } else { scores.iter().sum::<f64>() / scores.len() as f64 };
    (mean, scores.len())
}

/// Which way up a page is: reads a small copy at 0/90/180/270 degrees and keeps
/// the turn with the highest mean word confidence (more words breaks a tie).
/// The rule from an earlier OCR batch script: word count alone rewards garbage
/// segmentation on sideways pages. An upright page that already reads well
/// stops after the first try.
pub(crate) fn best_rotation(image: &std::path::Path, lang: &str, work: &std::path::Path) -> u32 {
    let small = work.join("orient.png");
    if !image::convert(image, &small, &image::Edit { max: Some(1200), ..Default::default() }) {
        return 0;
    }
    let (conf, words) = read_confidence(&small, lang);
    // ponytail: threshold picked by eye; most pages are upright, so this skips the other three passes.
    let mut best = (0u32, conf, words);
    if conf < 85.0 || words < 15 {
        // The three other turns read side by side.
        let tries: Vec<(u32, f64, usize)> = std::thread::scope(|sc| {
            let jobs: Vec<_> = [90u32, 180, 270]
                .into_iter()
                .map(|turn| {
                    let (small, work) = (&small, work);
                    sc.spawn(move || {
                        let r = work.join(format!("orient-{turn}.png"));
                        image::convert(small, &r, &image::Edit { rotate: turn, ..Default::default() }).then(|| {
                            let (c, w) = read_confidence(&r, lang);
                            (turn, c, w)
                        })
                    })
                })
                .collect();
            jobs.into_iter().filter_map(|j| j.join().ok().flatten()).collect()
        });
        for t in tries {
            if t.1 > best.1 || (t.1 == best.1 && t.2 > best.2) {
                best = t;
            }
        }
    }
    for f in std::fs::read_dir(work).into_iter().flatten().flatten() {
        if f.file_name().to_string_lossy().starts_with("orient") {
            let _ = std::fs::remove_file(f.path());
        }
    }
    best.0
}

/// Turns the page the right way up when `auto` is on: returns the image to use
/// from here on (a rotated PNG next to it, or the original) and the turn in degrees.
pub(crate) fn upright(image: &std::path::Path, lang: &str, auto: bool) -> (std::path::PathBuf, u32) {
    let work = image.parent().unwrap_or(std::path::Path::new("."));
    let turn = if auto { best_rotation(image, lang, work) } else { 0 };
    let turned = image.with_extension("upright.png");
    if turn != 0 && image::convert(image, &turned, &image::Edit { rotate: turn, ..Default::default() }) {
        (turned, turn)
    } else {
        (image.to_path_buf(), 0)
    }
}

pub(crate) fn with_fields(mut base: Value, extra: Value) -> Value {
    if let (Some(b), Some(e)) = (base.as_object_mut(), extra.as_object()) {
        b.extend(e.clone());
    }
    base
}
