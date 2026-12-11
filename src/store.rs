//! Saved printers: one JSON file each on this computer.

use crate::*;

pub(crate) fn printers_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| ".".into())
        .join("printer-control-center/printers")
}

/// Ids become file names, so only letters, digits, `-` and `_`.
pub(crate) fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub(crate) fn printer_file(id: &str) -> std::path::PathBuf {
    printers_dir().join(format!("{id}.json"))
}

/// What goes in the file: the printer, without page-only fields.
pub(crate) fn save_printer(p: &Value) -> io::Result<()> {
    let id = p["id"].as_str().filter(|id| valid_id(id)).ok_or(io::ErrorKind::InvalidInput)?;
    let mut keep = p.clone();
    if let Some(o) = keep.as_object_mut() {
        o.remove("saved");
        o.remove("file");
    }
    std::fs::create_dir_all(printers_dir())?;
    std::fs::write(printer_file(id), serde_json::to_string_pretty(&keep).unwrap_or_default())
}

pub(crate) fn load_printer(id: &str) -> Option<Value> {
    if !valid_id(id) {
        return None;
    }
    serde_json::from_str(&std::fs::read_to_string(printer_file(id)).ok()?).ok()
}

/// Adds the fields the page shows: whether it's saved and where.
pub(crate) fn with_file(mut p: Value, saved: bool) -> Value {
    let file = p["id"].as_str().filter(|_| saved).map(|id| printer_file(id).display().to_string());
    p["saved"] = json!(saved);
    p["file"] = json!(file);
    p
}

pub(crate) fn saved_printers() -> Vec<Value> {
    let mut out: Vec<Value> = std::fs::read_dir(printers_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| load_printer(e.path().file_stem()?.to_str()?))
        .map(|p| with_file(p, true))
        .collect();
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    out
}
