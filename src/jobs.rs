//! What the printer is doing: its screen and this app's running jobs.

use crate::*;

// Every scan, resolution check and print this app runs is listed while it runs,
// with the device that asked for it, so a "busy" answer can say what's busy.

pub(crate) struct Job {
    pub(crate) id: u64,
    pub(crate) host: String,
    pub(crate) kind: &'static str,
    pub(crate) from: String,
    pub(crate) started: std::time::Instant,
}

pub(crate) static JOBS: std::sync::Mutex<Vec<Job>> = std::sync::Mutex::new(Vec::new());

thread_local! {
    /// The address of the device whose request this thread is serving.
    pub(crate) static CLIENT: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Listed until dropped.
pub(crate) struct JobGuard(u64);

impl Drop for JobGuard {
    fn drop(&mut self) {
        JOBS.lock().unwrap_or_else(|e| e.into_inner()).retain(|j| j.id != self.0);
    }
}

pub(crate) fn begin_job(host: &str, kind: &'static str) -> JobGuard {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let from = CLIENT.with(|c| c.borrow().clone());
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).push(Job { id, host: host.into(), kind, from, started: std::time::Instant::now() });
    JobGuard(id)
}

/// Which printer a job is for: its address, or its id for a USB printer.
pub(crate) fn job_key(p: &Value) -> String {
    let key = if usb_key(p).is_some() { &p["id"] } else { &p["host"] };
    key.as_str().unwrap_or("").to_string()
}

/// What a printer is doing: what its own screen says, and this app's jobs on it.
pub(crate) fn activity(p: &Value) -> Value {
    let screen = match usb_key(p) {
        Some(key) => usb_status_of(key).ok(),
        None => Printer::new(p["host"].as_str().unwrap_or("")).page(STATUS_PAGE).ok().map(|page| parse_status(&page)),
    };
    let target = job_key(p);
    let jobs: Vec<Value> = JOBS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|j| j.host == target)
        .map(|j| {
            let from = if j.from.is_empty() || j.from == "127.0.0.1" || j.from == "::1" { "this computer".to_string() } else { j.from.clone() };
            json!({ "kind": j.kind, "from": from, "seconds": j.started.elapsed().as_secs() })
        })
        .collect();
    json!({
        "lcd": screen.as_ref().map(|s| s["lcd"].clone()),
        "level": screen.as_ref().map(|s| s["level"].clone()),
        "jobs": jobs,
    })
}

/// The scanner stayed busy: say why, as far as anyone can tell.
pub(crate) fn busy_reply(p: &Value) -> ApiReply {
    let what = activity(p);
    let msg = if what["jobs"].as_array().is_some_and(|j| !j.is_empty()) {
        "The scanner is busy with another job from this app (listed below). Wait for it to finish, then try again."
    } else if usb_key(p).is_some() {
        "The scanner stayed busy for 30 seconds, and not because of this app: another program on this computer (Image Capture or a Brother driver) or someone at the printer has it. Close that program or press Stop/Exit on the printer, then try again."
    } else {
        "The scanner stayed busy for 30 seconds, and not because of this app: someone at the printer (copying or scanning) or another computer has it. Press Stop/Exit on the printer, then try again."
    };
    (409, json!({ "error": msg, "activity": what }))
}
