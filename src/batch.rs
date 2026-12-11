//! Scanning many pages into one batch, saved in the background.

use crate::*;

// A flatbed takes one sheet at a time, so a batch is: scan, swap the paper, scan
// again. Each page's text is read on its own thread while the next page scans.
// State lives on disk in the batch folder, so threads and requests only share files.

pub(crate) fn batch_root() -> std::path::PathBuf {
    std::env::temp_dir().join("pcc-batches")
}

/// The folder of an existing batch; ids are `b` plus digits.
pub(crate) fn batch_dir(bid: &str) -> Option<std::path::PathBuf> {
    let ok = bid.len() > 1 && bid.len() <= 24 && bid.starts_with('b') && bid[1..].chars().all(|c| c.is_ascii_digit());
    ok.then(|| batch_root().join(bid)).filter(|d| d.is_dir())
}

pub(crate) fn batch_meta(dir: &std::path::Path) -> Value {
    std::fs::read_to_string(dir.join("batch.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

pub(crate) fn save_batch_meta(dir: &std::path::Path, meta: &Value) {
    let _ = std::fs::write(dir.join("batch.json"), meta.to_string());
}

/// Pages kept so far, in order (undone and same-page scans are not in it).
pub(crate) fn kept(meta: &Value) -> Vec<u64> {
    meta["pages"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect()
}

/// A 128×128 gray thumbnail (as BMP) to tell whether two scans show the
/// same sheet. The scanner repeats an untouched sheet almost pixel for pixel.
pub(crate) fn thumbnail(image: &std::path::Path) -> Option<Vec<u8>> {
    let out = image.with_extension("thumb.bmp");
    let ok = image::convert(image, &out, &image::Edit { exact: Some(128), ..Default::default() });
    bmp_pixels(&std::fs::read(&out).ok().filter(|_| ok)?)
}

/// The pixel bytes of a BMP file (after its header).
pub(crate) fn bmp_pixels(bmp: &[u8]) -> Option<Vec<u8>> {
    let start = u32::from_le_bytes(bmp.get(10..14)?.try_into().ok()?) as usize;
    bmp.get(start..).map(<[u8]>::to_vec)
}

/// Same sheet when fewer than 0.2 % of thumbnail samples differ noticeably.
// ponytail: tuned for "forgot to swap the paper"; a sheet moved on the glass counts as new.
pub(crate) fn same_sheet(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && !a.is_empty() && a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 24).count() * 500 < a.len()
}

pub(crate) fn batch_action(p: &Value, req: &Value) -> Result<ApiReply, ApiReply> {
    use brother_netscan::{Dpi, Mode, ScanOptions};
    let bid = req["batch"].as_str().unwrap_or("");
    let open = || batch_dir(bid).ok_or_else(|| fail(404, "That batch has ended. Start scanning again."));
    match req["action"].as_str().unwrap_or("") {
        "start" => {
            let lang = req["lang"].as_str().unwrap_or("tha+eng");
            if !OCR_LANGS.contains(&lang) {
                return Err(fail(422, "Choose Thai and English, English, or Thai."));
            }
            let mode = req["mode"].as_str().unwrap_or("gray");
            let dpi = req["dpi"].as_u64().unwrap_or(300);
            if !["gray", "color"].contains(&mode) || dpi.to_string().parse::<Dpi>().is_err() {
                return Err(fail(422, "Choose a resolution and mode from the lists."));
            }
            let formats = wanted_formats(&req["formats"])?;
            // Old batches (a day untouched) go away.
            for old in std::fs::read_dir(batch_root()).into_iter().flatten().flatten() {
                if old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(86_400)) {
                    let _ = std::fs::remove_dir_all(old.path());
                }
            }
            let bid = format!("b{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()));
            let dir = batch_root().join(&bid);
            std::fs::create_dir_all(&dir).map_err(|_| fail(500, "Couldn't save on this computer. Check free disk space."))?;
            save_batch_meta(&dir, &json!({
                "printer": p["id"], "dpi": dpi, "mode": mode, "lang": lang,
                "formats": formats, "combine": req["combine"] != false, "auto_rotate": req["auto_rotate"] != false, "dest": save_to_of(p), "pages": [], "next": 1,
            }));
            Ok((200, json!({ "batch": bid })))
        }
        "scan" => {
            let dir = open()?;
            let mut meta = batch_meta(&dir);
            if finished(&meta) {
                return Err(fail(409, "This batch is being saved. Start a new one to scan more pages."));
            }
            let n = meta["next"].as_u64().unwrap_or(1);
            let mode = if meta["mode"] == "color" { Mode::Color } else { Mode::Gray };
            let dpi: Dpi = meta["dpi"].as_u64().unwrap_or(300).to_string().parse().unwrap_or_default();
            // A color scan is `.jpe`, not `.jpg`: `<n>.jpg` is its preview, and `<n>.jpeg` a JPEG output file.
            let image = dir.join(format!("{n}.{}", if mode == Mode::Gray { "pgm" } else { "jpe" }));
            clear_stop(bid);
            let scanned = scan_patiently(p, "Scanning a page of a batch", ScanOptions { dpi, mode }, &image, Some(bid));
            // Stopped mid-page: the page isn't kept, and the next scan takes its number.
            if clear_stop(bid) {
                let _ = std::fs::remove_file(&image);
                return Ok((200, json!({ "stopped": true, "pages": kept(&meta).len() })));
            }
            scanned?;
            meta["next"] = json!(n + 1);
            let mut pages = kept(&meta);
            let thumb = thumbnail(&image);
            let prev = pages.last().and_then(|l| std::fs::read(dir.join(format!("{l}.thumb.bmp"))).ok()).and_then(|b| bmp_pixels(&b));
            if let (Some(new), Some(prev)) = (&thumb, &prev)
                && same_sheet(new, prev)
            {
                let _ = std::fs::remove_file(&image);
                let _ = std::fs::remove_file(image.with_extension("thumb.bmp"));
                save_batch_meta(&dir, &meta);
                return Ok((200, json!({ "duplicate": true, "pages": pages.len() })));
            }
            pages.push(n);
            meta["pages"] = json!(pages);
            save_batch_meta(&dir, &meta);
            let preview = make_preview(&image, &dir.join(format!("{n}.jpg")), 1000).then(|| format!("/api/batch/{bid}/{n}.jpg"));
            // Read the text while the next sheet scans, then save this page's files right away.
            let (dir2, bid2) = (dir.clone(), bid.to_string());
            std::thread::spawn(move || read_page(&dir2, &bid2, n));
            Ok((200, json!({ "page": pages.len(), "pages": pages.len(), "duplicate": false, "preview": preview })))
        }
        "status" => Ok((200, batch_status(&open()?, bid))),
        "undo" => {
            let dir = open()?;
            let mut meta = batch_meta(&dir);
            if finished(&meta) {
                return Err(fail(409, "This batch is being saved, so its pages can't change."));
            }
            let mut pages = kept(&meta);
            if let Some(n) = pages.pop() {
                // Files already saved for that page are removed from Save to as well.
                for f in page_files(&dir, n) {
                    let _ = std::fs::remove_file(f["file"].as_str().unwrap_or(""));
                }
                for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                    if e.file_name().to_string_lossy().split('.').next() == Some(&n.to_string()) {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
            meta["pages"] = json!(pages);
            save_batch_meta(&dir, &meta);
            Ok((200, json!({ "pages": pages.len() })))
        }
        // Saving runs in the background, so the scanner is free for the next batch at once.
        "finish" => {
            let dir = open()?;
            let mut meta = batch_meta(&dir);
            let pages = kept(&meta).len();
            if pages == 0 {
                return Err(fail(422, "Scan at least one page first."));
            }
            let Some(guard) = Busy::take(bid) else {
                return Ok((200, json!({ "queued": true, "pages": pages })));
            };
            meta["finishing"] = json!(true);
            for k in ["result", "error"] {
                meta.as_object_mut().map(|m| m.remove(k));
            }
            save_batch_meta(&dir, &meta);
            let bid = bid.to_string();
            std::thread::spawn(move || {
                let out = finish_batch(&dir, &bid);
                let mut meta = batch_meta(&dir);
                match out {
                    Ok(saved) => meta["result"] = saved,
                    Err((_, e)) => meta["error"] = e["error"].clone(),
                }
                save_batch_meta(&dir, &meta);
                drop(guard);
            });
            Ok((200, json!({ "queued": true, "pages": pages })))
        }
        // Stops the page being scanned; its scan request answers `{stopped: true}`.
        "stop" => {
            open()?;
            ask_stop(bid);
            Ok((200, json!({ "stopping": true })))
        }
        // Off the list: the batch's working folder goes; files already in Save to stay.
        "remove" => {
            let dir = open()?;
            if Busy::running(bid) {
                return Err(fail(409, "This batch is still being saved. Remove it once it's done."));
            }
            let _ = std::fs::remove_dir_all(&dir);
            Ok((200, json!({ "removed": bid })))
        }
        _ => Err(fail(404, "Not found")),
    }
}

/// Batch work running in this process: `<batch>` while it's saved, `<batch>/<page>`
/// while a page's text is read. Disk says what a batch should be doing; this says
/// whether anything still is (after a restart, nothing is).
pub(crate) static BUSY: std::sync::Mutex<std::collections::BTreeSet<String>> = std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Holds a `BUSY` entry until dropped.
pub(crate) struct Busy(String);

impl Busy {
    pub(crate) fn take(key: &str) -> Option<Busy> {
        BUSY.lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_string()).then(|| Busy(key.to_string()))
    }
    pub(crate) fn running(key: &str) -> bool {
        BUSY.lock().unwrap_or_else(|e| e.into_inner()).contains(key)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// Finish was pressed: no more scanning or undoing.
pub(crate) fn finished(meta: &Value) -> bool {
    meta["finishing"] == true
}

/// Reads one page's text, then saves its files like a single scan. A batch joined
/// into one PDF leaves the PDF to Finish. Marks the page `.done` or `.error`.
pub(crate) fn read_page(dir: &std::path::Path, bid: &str, n: u64) {
    let Some(_reading) = Busy::take(&format!("{bid}/{n}")) else { return };
    let meta = batch_meta(dir);
    let base = dir.join(n.to_string());
    let Some(image) = ["pgm", "jpe"].iter().map(|e| base.with_extension(e)).find(|p| p.exists()) else {
        let _ = std::fs::write(base.with_extension("error"), "The scan of this page is missing.");
        return;
    };
    let lang = meta["lang"].as_str().unwrap_or("tha+eng");
    let dpi = meta["dpi"].as_u64().unwrap_or(300) as u32;
    let combine = meta["combine"] != false;
    let formats: Vec<String> = wanted_formats(&meta["formats"]).unwrap_or_default().into_iter().filter(|f| !(combine && f == "pdf")).collect();
    // Turning the page waits for this thread so the next sheet's scan isn't slowed.
    let (image, turned) = upright(&image, lang, meta["auto_rotate"] != false);
    if turned != 0 {
        make_preview(&image, &base.with_extension("jpg"), 1000);
        let _ = std::fs::write(base.with_extension("rot"), turned.to_string());
    }
    if let Err((_, e)) = tesseract(&image, &base, lang, Some(dpi)) {
        let _ = std::fs::write(base.with_extension("error"), e["error"].as_str().unwrap_or("OCR failed"));
        return;
    }
    if !formats.is_empty() && kept(&batch_meta(dir)).contains(&n) {
        match deliver(&formats, &image, dir, n, Some(dpi), &meta["dest"]) {
            Ok(saved) => {
                let files: Vec<Value> = saved["files"].as_array().into_iter().flatten().cloned().map(|mut f| {
                    f["download"] = json!(format!("/api/batch/{bid}/{n}.{}", f["format"].as_str().unwrap_or("")));
                    f
                }).collect();
                let _ = std::fs::write(base.with_extension("saved.json"), json!(files).to_string());
            }
            Err((_, e)) => {
                let _ = std::fs::write(base.with_extension("error"), e["error"].as_str().unwrap_or("Couldn't save"));
                return;
            }
        }
    }
    let _ = std::fs::write(base.with_extension("done"), "");
}

/// A batch's progress: pages kept, pages done, files saved so far, errors, previews.
pub(crate) fn batch_status(dir: &std::path::Path, bid: &str) -> Value {
    let pages = kept(&batch_meta(dir));
    let files: Vec<Value> = pages.iter().flat_map(|n| page_files(dir, *n)).collect();
    let errors: Vec<String> = pages.iter().filter_map(|n| std::fs::read_to_string(dir.join(format!("{n}.error"))).ok().map(|e| format!("Page {n}: {e}"))).collect();
    // A turned page's preview is replaced; the query makes the browser fetch it again.
    let previews: Vec<String> = pages
        .iter()
        .filter(|n| dir.join(format!("{n}.jpg")).exists())
        .map(|n| match std::fs::read_to_string(dir.join(format!("{n}.rot"))) {
            Ok(r) => format!("/api/batch/{bid}/{n}.jpg?r={}", r.trim()),
            Err(_) => format!("/api/batch/{bid}/{n}.jpg"),
        })
        .collect();
    json!({ "pages": pages.len(), "ready": pages.iter().filter(|n| page_done(dir, **n)).count(), "files": files, "errors": errors, "previews": previews })
}

/// Waits for every page's text (reading again any page whose reader is gone, as after
/// a restart), then joins the PDF when asked. What a finished batch saved.
pub(crate) fn finish_batch(dir: &std::path::Path, bid: &str) -> Result<Value, ApiReply> {
    let meta = batch_meta(dir);
    let pages = kept(&meta);
    let start = std::time::Instant::now();
    loop {
        let waiting: Vec<u64> = pages.iter().copied().filter(|n| !page_done(dir, *n)).collect();
        if waiting.is_empty() {
            break;
        }
        for n in &waiting {
            if !Busy::running(&format!("{bid}/{n}")) {
                read_page(dir, bid, *n);
            }
        }
        // ponytail: one slow page fails the batch after 10 minutes; Try again carries on from there.
        if start.elapsed() > Duration::from_secs(600) {
            return Err(fail(504, "Reading the text took more than 10 minutes. Try again to carry on."));
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let mut status = batch_status(dir, bid);
    status["saved_to"] = save_to_view(&meta["dest"])["label"].clone();
    let wants_pdf = wanted_formats(&meta["formats"]).unwrap_or_default().iter().any(|f| f == "pdf");
    if meta["combine"] == false || !wants_pdf {
        return Ok(status);
    }
    let parts: Vec<std::path::PathBuf> = pages.iter().map(|n| dir.join(format!("{n}.pdf"))).filter(|f| f.exists()).collect();
    let joined = dir.join("combined.pdf");
    if !image::join_pdfs(&parts, &joined) {
        return Err(fail(503, "Couldn't join the pages into one PDF."));
    }
    // Hand the joined file to deliver() as a finished "pdf" export.
    let id: u64 = bid[1..].parse().unwrap_or(0);
    std::fs::copy(&joined, dir.join(format!("{id}.pdf"))).map_err(|_| fail(500, "Couldn't prepare the joined PDF."))?;
    let mut saved = deliver(&["pdf".to_string()], &joined, dir, id, None, &meta["dest"])?;
    saved["files"][0]["download"] = json!(format!("/api/batch/{bid}/combined.pdf"));
    saved["download"] = saved["files"][0]["download"].clone();
    // The pages' other formats, saved as they were read, follow the joined PDF.
    if let Some(files) = saved["files"].as_array_mut() {
        files.extend(status["files"].as_array().cloned().unwrap_or_default());
    }
    saved["pages"] = json!(pages.len());
    saved["errors"] = status["errors"].clone();
    Ok(saved)
}

/// This printer's batches, newest first, for the Background work list. `state` is
/// `open` (still scanning, or left unfinished), `saving`, `saved`, `failed`, or
/// `interrupted` (the app stopped while saving; Try again carries on).
pub(crate) fn batch_list(p: &Value) -> Value {
    let mut dirs: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(batch_root())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let bid = e.file_name().to_string_lossy().to_string();
            batch_dir(&bid).map(|d| (bid, d))
        })
        .collect();
    dirs.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then(b.0.cmp(&a.0)));
    let list: Vec<Value> = dirs
        .iter()
        .filter_map(|(bid, dir)| {
            let meta = batch_meta(dir);
            (meta["printer"] == p["id"]).then_some(())?;
            let status = batch_status(dir, bid);
            let state = if !finished(&meta) {
                "open"
            } else if Busy::running(bid) {
                "saving"
            } else if meta["result"].is_object() {
                "saved"
            } else if meta["error"].is_string() {
                "failed"
            } else {
                "interrupted"
            };
            let started: u64 = bid[1..].parse().unwrap_or(0);
            Some(json!({
                "batch": bid, "state": state, "started": started,
                "pages": status["pages"], "ready": status["ready"], "errors": status["errors"],
                "files": if state == "saved" { meta["result"]["files"].clone() } else { status["files"].clone() },
                "saved_to": save_to_view(&meta["dest"])["label"], "error": meta["error"],
            }))
        })
        .collect();
    json!({ "batches": list })
}

/// A batch page is done once its text is read and its files are saved, or it failed.
pub(crate) fn page_done(dir: &std::path::Path, n: u64) -> bool {
    dir.join(format!("{n}.done")).exists() || dir.join(format!("{n}.error")).exists()
}

/// The files saved so far for one page of a batch.
pub(crate) fn page_files(dir: &std::path::Path, n: u64) -> Vec<Value> {
    std::fs::read_to_string(dir.join(format!("{n}.saved.json"))).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// A file from a batch folder: `combined.pdf`, a page's preview `<page>.jpg`, a
/// page's output file `<page>.<format>`, or its line table `<page>.table`.
pub(crate) fn batch_file(url: &str) -> Option<(String, &'static str, Vec<u8>)> {
    let (bid, name) = url.strip_prefix("/api/batch/")?.split_once('/')?;
    let (page, ext) = name.split_once('.')?;
    let page_ok = !page.is_empty() && page.chars().all(|c| c.is_ascii_digit()) && (["jpg", "table"].contains(&ext) || FORMATS.contains(&ext));
    if name != "combined.pdf" && !page_ok {
        return None;
    }
    let (kind, data) = stored(&batch_dir(bid)?.join(page), ext)?;
    Some((format!("scan-{bid}-{name}"), kind, data))
}
