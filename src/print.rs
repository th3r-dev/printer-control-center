//! Printing files and copies with no driver.

use crate::*;

/// The file type from its first bytes, as the extension the renderer expects.
pub(crate) fn print_kind(file: &[u8]) -> Option<&'static str> {
    let at = |i: usize, sig: &[u8]| file.get(i..i + sig.len()) == Some(sig);
    Some(if at(0, b"%PDF") {
        "pdf"
    } else if at(0, &[0xff, 0xd8, 0xff]) {
        "jpg"
    } else if at(0, b"\x89PNG") {
        "png"
    } else if at(0, b"II*\0") || at(0, b"MM\0*") {
        "tiff"
    } else if at(4, b"ftyp") && [&b"heic"[..], b"heix", b"mif1", b"heim", b"heis"].iter().any(|b| at(8, b)) {
        "heic"
    } else if !file.is_empty() && std::str::from_utf8(file).is_ok_and(|t| !t.contains('\0')) {
        "txt"
    } else {
        return None;
    })
}

/// Prints a dropped or chosen file on the printer, with no driver: macOS turns it
/// into 600 dpi pages, brother-print encodes them in Brother's format and sends
/// them to port 9100. Checks the printer isn't showing an error first.
pub(crate) fn print_job(p: &Value, file: &[u8], query: &str) -> ApiReply {
    let q = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('=')).map(percent_decode);
    let Some(ext) = print_kind(file) else {
        return fail(422, "Print a PDF, JPEG, PNG, TIFF, HEIC or plain-text file.");
    };
    if file.len() > OCR_LIMIT {
        return fail(413, "That file is over 25 MB. Print fewer pages at a time.");
    }
    let copies: u16 = q("copies").unwrap_or("1".into()).parse().unwrap_or(0);
    if !(1..=99).contains(&copies) {
        return (422, json!({ "errors": { "copies": "Copies: 1 to 99." } }));
    }
    let pages = q("pages").map(|p| p.replace(' ', "")).filter(|p| !p.is_empty());
    if pages.as_deref().is_some_and(|p| !p.chars().all(|c| c.is_ascii_digit() || c == ',' || c == '-')) {
        return (422, json!({ "errors": { "pages": "Pages: numbers and ranges, like 1-3,5." } }));
    }
    let Ok(paper) = q("paper").unwrap_or("A4".into()).parse::<brother_print::Paper>() else {
        return (422, json!({ "errors": { "paper": "Choose a paper size from the list." } }));
    };
    if let Some(stop) = printer_error(p, "print") {
        return stop;
    }
    let run = || -> Result<ApiReply, ApiReply> {
        let (dir, _) = new_ocr_job()?;
        let name = q("name").unwrap_or_else(|| format!("document.{ext}"));
        let input = dir.join(format!("print.{ext}"));
        std::fs::write(&input, file).map_err(|_| fail(500, "Couldn't save the file on this computer. Check free disk space."))?;
        // brother-print turns HEIC into PNG with sips, which only a Mac has.
        let input = if ext == "heic" && !cfg!(target_os = "macos") {
            let png = dir.join("print.png");
            if !image::convert(&input, &png, &image::Edit::default()) {
                return Err(fail(422, "Couldn't open that HEIC file."));
            }
            png
        } else {
            input
        };
        let opts = brother_print::PrintOptions { copies, page_ranges: pages.clone(), paper, toner_save: q("toner_save").as_deref() == Some("1") };
        let sheets = print_file_on(p, &input, &name, &opts, "Printing")?;
        Ok((200, json!({ "ok": true, "sheets": sheets, "copies": copies, "paper": paper.ppd_name(), "name": name })))
    };
    run().unwrap_or_else(|e| e)
}

/// Refuses early when the printer's own screen shows an error (no paper, cover
/// open…): a job would only queue behind it. `what` is "print" or "copy".
pub(crate) fn printer_error(p: &Value, what: &str) -> Option<ApiReply> {
    let state = match usb_key(p) {
        Some(key) => usb_status_of(key).ok(),
        None => Printer::new(p["host"].as_str().unwrap_or("")).page(STATUS_PAGE).ok().map(|page| parse_status(&page)),
    };
    let st = state.filter(|st| st["level"] == "error")?;
    let lcd = st["lcd"].as_str().filter(|l| !l.is_empty()).unwrap_or("an error");
    Some(fail(409, &format!("The printer says \"{lcd}\". Fix that first (load paper, close the cover, or press Stop/Exit), then {what} again.")))
}

/// Renders `input`, encodes it for the printer and sends it over Wi-Fi or USB.
/// Returns the number of sheets per copy.
pub(crate) fn print_file_on(p: &Value, input: &std::path::Path, name: &str, opts: &brother_print::PrintOptions, kind: &'static str) -> Result<usize, ApiReply> {
    let _job = begin_job(&job_key(p), kind);
    let rendered = brother_print::render(input, opts).map_err(|e| fail(422, &format!("Couldn't prepare the pages: {e}")))?;
    let job = brother_print::encode(&rendered, &brother_print::job_name(std::path::Path::new(name)));
    match cable(p).as_deref() {
        Some(key) => {
            let dev = usb_device(key).ok_or_else(|| fail(502, USB_GONE))?;
            let _turn = USB_PRINTER_IF.lock().unwrap_or_else(|e| e.into_inner());
            dev.print(&job).map_err(|e| match e.kind() {
                io::ErrorKind::ResourceBusy => usb_fail(&e),
                _ => fail(502, &format!("Couldn't send the job to the printer over USB: {e}")),
            })?;
        }
        None => brother_print::send(p["host"].as_str().unwrap_or(""), &job).map_err(|e| fail(502, &format!("Couldn't send the job to the printer: {e}")))?,
    }
    Ok(rendered.len())
}

/// Scan the page on the glass and print it straight away: a copy made by the app,
/// so it gets the app's options (copies, paper, toner save, resolution, turning
/// the page upright). Gray only: the printer is black and white.
pub(crate) fn scan_and_print(p: &mut Value, req: &Value) -> Result<ApiReply, ApiReply> {
    use brother_netscan::{Dpi, Mode, ScanOptions};
    let copies = req["copies"].as_u64().unwrap_or(1);
    if !(1..=99).contains(&copies) {
        return Err((422, json!({ "errors": { "copies": "Copies: 1 to 99." } })));
    }
    let Ok(paper) = req["paper"].as_str().unwrap_or("A4").parse::<brother_print::Paper>() else {
        return Err((422, json!({ "errors": { "paper": "Choose a paper size from the list." } })));
    };
    let want = req["dpi"].as_u64().unwrap_or(300);
    let options = scan_options(p, false)?;
    let allowed: Vec<u64> = options["gray"].as_array().into_iter().flatten().filter_map(|o| o["dpi"].as_u64()).collect();
    let dpi = Some(want).filter(|w| allowed.contains(w)).and_then(|w| w.to_string().parse::<Dpi>().ok()).ok_or_else(|| {
        let list = allowed.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
        (422, json!({ "errors": { "dpi": format!("This scanner accepts {list} dpi.") } }))
    })?;
    // Check before scanning: no point copying onto a printer that can't print.
    if let Some(stop) = printer_error(p, "copy") {
        return Err(stop);
    }
    let (dir, id) = new_ocr_job()?;
    let scan = dir.join("copy.pgm");
    let info = scan_patiently(p, "Copying a page (scanning)", ScanOptions { dpi, mode: Mode::Gray }, &scan, None)?;
    let (scan, turned) = if req["auto_rotate"] == true { upright(&scan, "tha+eng", true) } else { (scan, 0) };
    // A PNG tagged with the scan's DPI prints at the page's real size.
    let page = dir.join("copy.png");
    if !image::convert(&scan, &page, &image::Edit { dpi: Some(dpi.value()), ..Default::default() }) {
        return Err(fail(500, "Couldn't prepare the scan for printing."));
    }
    let preview = make_preview(&page, &dir.join(format!("{id}.jpg")), 1400).then(|| format!("/api/ocr/{id}.jpg"));
    let opts = brother_print::PrintOptions { copies: copies as u16, page_ranges: None, paper, toner_save: req["toner_save"] == true };
    let sheets = print_file_on(p, &page, "Copy", &opts, "Copying a page (printing)")?;
    Ok((200, json!({
        "ok": true, "sheets": sheets, "copies": copies, "paper": paper.ppd_name(),
        "dpi": dpi.value(), "scanned": [info.scanned_dpi.0, info.scanned_dpi.1], "rotated": turned, "preview": preview,
    })))
}

/// `%XX` and `+` decoding for query values (file names may be Thai).
pub(crate) fn percent_decode(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::with_capacity(s.len()), 0);
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'+', _) => out.push(b' '),
            (b'%', Some(v)) => {
                out.push(v);
                i += 2;
            }
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
