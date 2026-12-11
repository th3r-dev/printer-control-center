//! The `th3-pcc` command line. Each command is one API call: sent to the web app
//! when it's running on this computer, so only one process ever holds the
//! printer, and run here through the same `dispatch()` when it isn't.

use crate::*;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "th3-pcc", version, about = "Print, copy and scan on a Brother printer, from the terminal or your phone.")]
#[command(after_help = "With no command, starts the web app (same as `th3-pcc serve`).")]
pub(crate) struct Cli {
    /// Port of the web app: served by `serve`, and used by the other commands when it's running.
    #[arg(long, global = true, default_value_t = 8080)]
    port: u16,
    /// Saved printer to use: its id, or the start of one (`usb`, `brn`). Needed when more than one is saved.
    #[arg(short, long, global = true, env = "TH3_PCC_PRINTER")]
    printer: Option<String>,
    /// Print the API's JSON reply instead of a summary.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand, Debug, PartialEq)]
enum Cmd {
    /// Start the web app.
    Serve,
    /// List saved printers.
    Printers,
    /// Find printers on the network and on USB.
    Discover,
    /// Save a printer: by its id from `discover`, or by IP address.
    Add {
        id: Option<String>,
        #[arg(long, conflicts_with = "id")]
        host: Option<String>,
    },
    /// Forget a saved printer (the printer itself isn't touched).
    Remove { printer: Option<String> },
    /// Connect a USB-connected printer to Wi-Fi (2.4 GHz WPA/WPA2).
    Wifi {
        /// Wi-Fi network name (SSID).
        ssid: String,
        /// Wi-Fi password.
        password: String,
    },
    /// What the printer's screen says, and its toner.
    Status,
    /// Print a PDF, JPEG, PNG, TIFF, HEIC or text file.
    Print {
        file: PathBuf,
        #[arg(short, long, default_value_t = 1)]
        copies: u16,
        /// Pages to print, like 1-3,5. All pages when left out.
        #[arg(long)]
        pages: Option<String>,
        #[arg(long, default_value = "A4")]
        paper: String,
        #[arg(long)]
        toner_save: bool,
    },
    /// Scan the page on the glass and print it.
    Copy {
        #[arg(short, long, default_value_t = 1)]
        copies: u16,
        #[arg(long, default_value = "A4")]
        paper: String,
        #[arg(long, default_value_t = 300)]
        dpi: u32,
        #[arg(long)]
        toner_save: bool,
        /// Turn the page upright before printing.
        #[arg(long)]
        upright: bool,
    },
    /// Scan the page on the glass, read its text, and save it.
    Scan {
        #[arg(long, default_value_t = 300)]
        dpi: u32,
        #[arg(long, default_value = "gray", value_parser = ["gray", "color"])]
        mode: String,
        #[arg(long, default_value = "tha+eng", value_parser = ["tha+eng", "eng", "tha"])]
        lang: String,
        /// Formats to save, comma-separated: pdf, xlsx, csv, tsv, jpeg, png, heic, tiff.
        #[arg(long, default_value = "pdf")]
        format: String,
    },
    /// What the printer's screen says, and the web app's running jobs.
    Jobs,
    /// Exit 0 when the web app answers on --port (for container health checks).
    #[command(hide = true)]
    Health,
}

/// Exit codes: 0 done, 1 the printer or the API said no, 2 a usage problem.
const USAGE: i32 = 2;

struct Ctx {
    port: u16,
    app: std::sync::Mutex<App>,
}

impl Ctx {
    /// One API call: to the running web app if it answers, else in this process.
    fn call(&self, method: &str, target: &str, body: &[u8]) -> ((u16, Value), bool) {
        if let Some(reply) = server_call(self.port, method, target, body) {
            return (reply, true);
        }
        let reply = match dispatch(&self.app, method, target, body) {
            Out::Json(r) => r,
            Out::Page | Out::File(..) => fail(500, "That isn't an API call."),
        };
        (reply, false)
    }
}

/// Sends the call to a PCC web app on this computer. None when nothing listens on the port.
fn server_call(port: u16, method: &str, target: &str, body: &[u8]) -> Option<(u16, Value)> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(600))).ok()?;
    let head = format!("{method} {target} HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len());
    s.write_all(head.as_bytes()).ok()?;
    s.write_all(body).ok()?;
    let raw = read_reply(&mut s).ok()?;
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let status = String::from_utf8_lossy(&raw[..end]).split_whitespace().nth(1)?.parse().ok()?;
    let value = serde_json::from_slice(&raw[end + 4..]).unwrap_or_else(|_| json!({ "error": "The web app on this port didn't answer with JSON." }));
    Some((status, value))
}

/// The saved printer `want` names: its id, or the only id starting with it.
/// With no `want`, the only saved printer.
fn resolve(want: Option<&str>, ids: &[String]) -> Result<String, String> {
    let list = || if ids.is_empty() { "No printers are saved. Run `th3-pcc discover`, then `th3-pcc add <id>`.".to_string() } else { format!("Saved printers: {}", ids.join(", ")) };
    let hits: Vec<&String> = match want {
        Some(w) if ids.iter().any(|id| id == w) => return Ok(w.to_string()),
        Some(w) => ids.iter().filter(|id| id.starts_with(w)).collect(),
        None => ids.iter().collect(),
    };
    match (hits.as_slice(), want) {
        ([one], _) => Ok((*one).clone()),
        ([], Some(w)) => Err(format!("No saved printer matches \"{w}\". {}", list())),
        (_, Some(w)) => Err(format!("\"{w}\" matches more than one printer. {}", list())),
        (_, None) => Err(format!("Choose a printer with --printer (or TH3_PCC_PRINTER). {}", list())),
    }
}

/// The API's refusal as one line: its `error`, or every field's message.
fn refusal(v: &Value) -> String {
    v["error"].as_str().map(str::to_string).unwrap_or_else(|| match v["errors"].as_object() {
        Some(errs) => errs.values().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        None => "The printer didn't do that.".into(),
    })
}

fn exit_code(status: u16) -> i32 {
    if (200..300).contains(&status) { 0 } else { 1 }
}

fn connection(p: &Value) -> &str {
    p["host"].as_str().unwrap_or("?")
}

fn printer_lines(list: &Value, mark_saved: bool) -> String {
    let rows: Vec<String> = list["printers"].as_array().into_iter().flatten().map(|p| {
        let saved = if mark_saved && p["saved"] == true { "  (saved)" } else { "" };
        format!("{:<22} {:<12} {:<15} {}{saved}", p["id"].as_str().unwrap_or("?"), p["model"].as_str().unwrap_or(""), connection(p), p["name"].as_str().unwrap_or(""))
    }).collect();
    if rows.is_empty() { "No printers.".into() } else { rows.join("\n") }
}

fn screen_lines(v: &Value) -> String {
    let mut out = format!("Screen: {}\nState:  {}", v["lcd"].as_str().filter(|l| !l.is_empty()).unwrap_or("(blank)"), v["level"].as_str().unwrap_or("unknown"));
    if let Some(t) = v["toner"].as_u64() {
        out += &format!("\nToner:  {t}%");
    }
    out
}

fn summary(cmd: &Cmd, v: &Value, via_server: bool) -> String {
    let plural = |n: u64, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    match cmd {
        Cmd::Printers => printer_lines(v, false),
        Cmd::Discover => printer_lines(v, true),
        Cmd::Add { .. } => format!("Saved {} as {}", v["printer"]["name"].as_str().unwrap_or("the printer"), v["printer"]["id"].as_str().unwrap_or("?")),
        Cmd::Remove { .. } => "Removed.".into(),
        Cmd::Wifi { .. } => {
            if v["joined"].as_bool() == Some(true) {
                format!("Connected to {} at {}", v["ssid"].as_str().unwrap_or("?"), v["ip"].as_str().unwrap_or("?"))
            } else {
                v["error"].as_str().unwrap_or("Couldn't connect.").to_string()
            }
        }
        Cmd::Status => screen_lines(v),
        Cmd::Print { .. } | Cmd::Copy { .. } => format!(
            "Sent to the printer: {} × {}, {}",
            plural(v["sheets"].as_u64().unwrap_or(1), "sheet", "sheets"),
            plural(v["copies"].as_u64().unwrap_or(1), "copy", "copies"),
            v["paper"].as_str().unwrap_or("")
        ),
        Cmd::Scan { .. } => {
            let files: Vec<String> = v["files"].as_array().into_iter().flatten().filter_map(|f| f["file"].as_str()).map(|f| format!("Saved: {f}")).collect();
            if files.is_empty() { "Scanned.".into() } else { files.join("\n") }
        }
        Cmd::Jobs => {
            let jobs: Vec<String> = v["jobs"].as_array().into_iter().flatten().map(|j| format!("  {} (from {}, {} s)", j["kind"].as_str().unwrap_or("?"), j["from"].as_str().unwrap_or("?"), j["seconds"].as_u64().unwrap_or(0))).collect();
            let list = match (jobs.is_empty(), via_server) {
                (_, false) => "Jobs:   the web app isn't running, so there are none to show.".to_string(),
                (true, true) => "Jobs:   none".to_string(),
                (false, true) => format!("Jobs:\n{}", jobs.join("\n")),
            };
            format!("{}\n{list}", screen_lines(v))
        }
        Cmd::Serve | Cmd::Health => String::new(),
    }
}

/// Runs one command line and returns its exit code.
pub(crate) fn run(args: impl IntoIterator<Item = impl Into<std::ffi::OsString> + Clone>) -> i32 {
    let cli = match Cli::try_parse_from(args) {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            return e.exit_code();
        }
    };
    let cmd = cli.cmd.unwrap_or(Cmd::Serve);
    if cmd == Cmd::Serve {
        serve(cli.port);
        return 0;
    }
    // Only the web app itself counts: no in-process fallback here.
    if cmd == Cmd::Health {
        return match server_call(cli.port, "GET", "/api/printers", b"") {
            Some((200, _)) => 0,
            _ => 1,
        };
    }
    match request(&cli.printer, &cmd, cli.port) {
        Err(msg) => {
            eprintln!("{msg}");
            USAGE
        }
        Ok(((status, v), via_server)) => {
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            } else if exit_code(status) == 0 {
                println!("{}", summary(&cmd, &v, via_server));
            }
            if exit_code(status) != 0 {
                eprintln!("{}", refusal(&v));
            }
            exit_code(status)
        }
    }
}

/// Builds and sends the API call for `cmd`. Err is a usage problem, found before any printer is asked.
fn request(want: &Option<String>, cmd: &Cmd, port: u16) -> Result<((u16, Value), bool), String> {
    let file = match cmd {
        Cmd::Print { file, .. } => Some(std::fs::read(file).map_err(|e| format!("Can't read {}: {e}", file.display()))?),
        _ => None,
    };
    let ctx = Ctx { port, app: std::sync::Mutex::new(App::default()) };
    let printer = || resolve_with(&ctx, want.as_deref());
    let body = |v: Value| v.to_string().into_bytes();
    Ok(match cmd {
        Cmd::Serve | Cmd::Health => unreachable!("handled in run()"),
        Cmd::Printers => ctx.call("GET", "/api/printers", b""),
        Cmd::Discover => ctx.call("GET", "/api/discover", b""),
        Cmd::Add { host: Some(host), .. } => ctx.call("POST", "/api/printers/by-address", &body(json!({ "host": host }))),
        Cmd::Add { id: Some(id), .. } => {
            ctx.call("GET", "/api/discover", b"");
            ctx.call("POST", "/api/printers", &body(json!({ "id": id })))
        }
        Cmd::Add { .. } => return Err("Give a printer id from `th3-pcc discover`, or --host <IP address>.".into()),
        Cmd::Remove { printer: named } => {
            let id = resolve_with(&ctx, named.as_deref().or(want.as_deref()))?;
            ctx.call("DELETE", &format!("/api/printers/{id}"), b"")
        }
        Cmd::Wifi { ssid, password } => ctx.call("POST", "/api/wifi-usb", &body(json!({ "ssid": ssid, "password": password }))),
        Cmd::Status => ctx.call("GET", &format!("/api/printers/{}/status", printer()?), b""),
        Cmd::Jobs => ctx.call("GET", &format!("/api/printers/{}/jobs", printer()?), b""),
        Cmd::Print { file: path, copies, pages, paper, toner_save } => {
            let mut q = BTreeMap::new();
            q.insert("copies".to_string(), copies.to_string());
            q.insert("paper".to_string(), paper.clone());
            q.insert("toner_save".to_string(), u8::from(*toner_save).to_string());
            q.insert("name".to_string(), path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            if let Some(p) = pages {
                q.insert("pages".to_string(), p.clone());
            }
            ctx.call("POST", &format!("/api/printers/{}/print?{}", printer()?, urlencode(&q)), file.as_deref().unwrap_or_default())
        }
        Cmd::Copy { copies, paper, dpi, toner_save, upright } => ctx.call(
            "POST",
            &format!("/api/printers/{}/copy", printer()?),
            &body(json!({ "copies": copies, "paper": paper, "dpi": dpi, "toner_save": toner_save, "auto_rotate": upright })),
        ),
        Cmd::Scan { dpi, mode, lang, format } => ctx.call(
            "POST",
            &format!("/api/printers/{}/scan", printer()?),
            &body(json!({ "dpi": dpi, "mode": mode, "lang": lang, "formats": format })),
        ),
    })
}

fn resolve_with(ctx: &Ctx, want: Option<&str>) -> Result<String, String> {
    let ((_, list), _) = ctx.call("GET", "/api/printers", b"");
    let ids: Vec<String> = list["printers"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str().map(str::to_string)).collect();
    resolve(want, &ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(std::iter::once("th3-pcc").chain(args.iter().copied())).unwrap()
    }

    #[test]
    fn no_command_serves_on_the_old_flag() {
        let cli = parse(&["--port", "9000"]);
        assert_eq!((cli.cmd, cli.port), (None, 9000));
        assert_eq!(parse(&["serve"]).cmd, Some(Cmd::Serve));
        assert_eq!(parse(&[]).port, 8080);
    }

    #[test]
    fn print_takes_its_options_and_global_flags_anywhere() {
        let cli = parse(&["print", "a.pdf", "-c", "2", "--pages", "1-3", "-p", "usb", "--json"]);
        assert_eq!(cli.printer.as_deref(), Some("usb"));
        assert!(cli.json);
        let Some(Cmd::Print { copies, pages, paper, .. }) = cli.cmd else { panic!("not print") };
        assert_eq!((copies, pages.as_deref(), paper.as_str()), (2, Some("1-3"), "A4"));
        assert!(Cli::try_parse_from(["th3-pcc", "scan", "--mode", "sepia"]).is_err());
        assert!(Cli::try_parse_from(["th3-pcc", "add", "brn1", "--host", "10.0.0.2"]).is_err());
    }

    #[test]
    fn printer_resolves_by_id_prefix_or_the_only_one() {
        let ids = vec!["brn001122334455".to_string(), "usb-0a1b2c3d4e5f".to_string()];
        assert_eq!(resolve(Some("usb"), &ids).unwrap(), "usb-0a1b2c3d4e5f");
        assert_eq!(resolve(Some("brn001122334455"), &ids).unwrap(), "brn001122334455");
        assert!(resolve(None, &ids).unwrap_err().contains("--printer"));
        assert!(resolve(Some("x"), &ids).unwrap_err().contains("No saved printer"));
        let twins = vec!["usb-a".to_string(), "usb-b".to_string()];
        assert!(resolve(Some("usb"), &twins).unwrap_err().contains("more than one"));
        assert_eq!(resolve(None, &ids[..1]).unwrap(), "brn001122334455");
        assert!(resolve(None, &[]).unwrap_err().contains("discover"));
    }

    #[test]
    fn exit_codes_and_refusals() {
        assert_eq!((exit_code(200), exit_code(409), exit_code(0)), (0, 1, 1));
        assert_eq!(refusal(&json!({ "error": "No paper." })), "No paper.");
        assert_eq!(refusal(&json!({ "errors": { "copies": "Copies: 1 to 99." } })), "Copies: 1 to 99.");
    }

    #[test]
    fn a_missing_file_is_a_usage_error_before_any_printer_is_asked() {
        assert_eq!(run(["th3-pcc", "--port", "1", "print", "/nonexistent/th3-pcc-test.pdf"]), USAGE);
    }

    #[test]
    fn falls_back_to_this_process_when_no_web_app_answers() {
        assert!(server_call(1, "GET", "/api/printers", b"").is_none());
        assert_eq!(run(["th3-pcc", "--port", "1", "health"]), 1);
        let ctx = Ctx { port: 1, app: std::sync::Mutex::new(App::default()) };
        let ((status, v), via_server) = ctx.call("GET", "/api/printers", b"");
        assert_eq!((status, via_server), (200, false));
        assert!(v["printers"].is_array());
    }
}
