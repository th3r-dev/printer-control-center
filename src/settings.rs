//! Every setting on the printer's own web pages.

use crate::*;

// The printer's web pages are its settings menu. Instead of hard-coding them, the
// app walks the menu once (cached in the printer's file), and builds a form from
// whatever page is opened: labels from its <dt>/<label> text, choices from its
// <option>s, current values from the page itself.

/// Pages never offered: they reset or print, only show status, would lock this app
/// out (IP filter), or are covered elsewhere (admin password, setup wizard).
pub(crate) const SKIP_PAGES: [&str; 10] = [
    "/admin/default.html", "/admin/password.html", "/general/lists.html", "/general/find.html",
    "/general/status.html", "/general/reflesh.html", "/general/information.html", "/net/net/net.html",
    "/net/wireless/setupwizard.html", "/net/security/ipfilter.html",
];

/// Settings this app depends on: shown, never changed from here.
pub(crate) const LOCKED: [(&str, &str); 3] = [
    ("B465", "This app talks to the printer through its web pages, so they stay on."),
    ("B46d", "Scanning from this app needs Network Scan, so it stays on."),
    ("B474", "Finding printers needs mDNS, so it stays on."),
];

/// Pages whose changes take the printer off the network for a moment.
pub(crate) fn disconnects(path: &str) -> bool {
    path.starts_with("/net/wireless/") || path == "/net/net/protocol.html"
}

pub(crate) fn section_of(path: &str) -> &'static str {
    match path.split('/').nth(1).unwrap_or("") {
        "general" => "General",
        "copy" => "Copy",
        "print" => "Print",
        "admin" => "Administrator",
        "net" if path.starts_with("/net/wireless/") => "Wireless",
        "net" => "Network",
        _ => "Other",
    }
}

/// A start or end tag, and the text that follows it up to the next tag.
pub(crate) struct Ev {
    pub(crate) start: bool,
    pub(crate) tag: Tag,
    pub(crate) text: String,
}

pub(crate) fn events(page: &str) -> Vec<Ev> {
    let mut out = Vec::new();
    let mut rest = 0;
    while let Some(lt) = page[rest..].find('<').map(|i| rest + i) {
        let Some(gt) = page[lt..].find('>').map(|i| lt + i) else { break };
        rest = gt + 1;
        let inner = &page[lt + 1..gt];
        let next = page[rest..].find('<').map_or(page.len(), |i| rest + i);
        let text = unescape(&page[rest..next]).replace('\u{a0}', " ").split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(name) = inner.strip_prefix('/') {
            let tag = Tag { name: name.trim().to_ascii_lowercase(), attrs: Vec::new(), end: rest };
            out.push(Ev { start: false, tag, text });
        } else if !inner.starts_with(['!', '?'])
            && let Some(tag) = tags(&page[lt..=gt]).pop()
        {
            out.push(Ev { start: true, tag, text });
        }
    }
    out
}

/// The settings form on a page, as groups of labelled fields with their choices.
pub(crate) fn page_fields(page: &str) -> Vec<Value> {
    let evs = events(page);
    // The settings form is the one holding B-code fields (the login box isn't).
    let Some(form_at) = evs.iter().enumerate().filter(|(_, e)| e.start && e.tag.name == "form").map(|(i, _)| i).find(|&i| {
        // Not the login or logout box: the settings form has a visible B-code field.
        let inside: Vec<&Tag> = evs[i + 1..].iter().take_while(|e| !(e.start && e.tag.name == "form")).filter(|e| e.start).map(|e| &e.tag).collect();
        let visible = |t: &&&Tag| t.name == "select" || (t.name == "input" && !matches!(t.attr("type").unwrap_or("text"), "hidden" | "submit" | "button" | "image" | "reset"));
        !inside.iter().any(|t| t.attr("name") == Some("loginurl"))
            && inside.iter().filter(visible).any(|t| t.attr("name").is_some_and(|n| n.starts_with('B') && n.len() <= 4))
    }) else {
        return Vec::new();
    };
    let (mut groups, mut fields): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
    let (mut group, mut label, mut dt): (String, String, Option<(bool, String)>) = (String::new(), String::new(), None);
    let (mut select, mut pending): (Option<usize>, Option<(usize, String)>) = (None, None);
    let flush = |groups: &mut Vec<Value>, fields: &mut Vec<Value>, title: &str| {
        if !fields.is_empty() {
            groups.push(json!({ "title": title, "fields": std::mem::take(fields) }));
        }
    };
    for e in &evs[form_at + 1..] {
        let t = &e.tag;
        if !e.start {
            match t.name.as_str() {
                "form" => break,
                "dt" => {
                    if let Some((sub, text)) = dt.take().filter(|(_, x)| !x.is_empty()) {
                        if !sub {
                            flush(&mut groups, &mut fields, &group);
                            group = text.clone();
                        }
                        label = text;
                    }
                }
                "select" => select = None,
                "label" => {
                    // Text inside <label>…</label> names the checkbox or radio it wraps.
                    if let Some((i, text)) = pending.take().filter(|(i, _)| *i < fields.len()) {
                        let f = &mut fields[i];
                        if f["type"] == "checkbox" {
                            f["label"] = json!(text);
                        } else if let Some(o) = f["options"].as_array_mut().and_then(|o| o.last_mut()) {
                            o["label"] = json!(text);
                        }
                    }
                }
                _ => {}
            }
            if let Some((_, text)) = pending.as_mut() {
                text.push_str(&e.text);
            }
            continue;
        }
        let name = t.attr("name").unwrap_or("").to_string();
        let disabled = t.has("disabled");
        match t.name.as_str() {
            "dt" => dt = Some((false, e.text.clone())),
            "span" if dt.is_some() => {
                if let Some(d) = dt.as_mut() {
                    *d = (true, e.text.clone());
                }
            }
            "select" if !name.is_empty() && !disabled => {
                fields.push(json!({ "name": name, "label": label, "type": "select", "value": "", "options": [] }));
                select = Some(fields.len() - 1);
            }
            "option" => {
                if let Some(i) = select {
                    let v = t.attr("value").unwrap_or("").to_string();
                    if t.has("selected") || fields[i]["value"] == "" {
                        fields[i]["value"] = json!(v);
                    }
                    fields[i]["options"].as_array_mut().unwrap().push(json!({ "value": v, "label": e.text }));
                }
            }
            "input" if !name.is_empty() && !disabled => {
                let kind = t.attr("type").unwrap_or("text").to_ascii_lowercase();
                let value = t.attr("value").unwrap_or("").to_string();
                let max = t.attr("maxlength").and_then(|m| m.parse::<u32>().ok());
                match kind.as_str() {
                    "text" | "password" => fields.push(json!({ "name": name, "label": label, "type": kind, "value": value, "max_length": max })),
                    "checkbox" => {
                        fields.push(json!({ "name": name, "label": label, "type": "checkbox", "value": value, "checked": t.has("checked") }));
                        pending = Some((fields.len() - 1, e.text.clone()));
                    }
                    "radio" => {
                        let i = match fields.iter().position(|f| f["name"] == name.as_str()) {
                            Some(i) => i,
                            None => {
                                fields.push(json!({ "name": name, "label": label, "type": "radio", "value": "", "options": [] }));
                                fields.len() - 1
                            }
                        };
                        if t.has("checked") {
                            fields[i]["value"] = json!(value);
                        }
                        fields[i]["options"].as_array_mut().unwrap().push(json!({ "value": value, "label": e.text }));
                        pending = Some((i, e.text.clone()));
                    }
                    _ => {} // hidden fields and buttons are submitted as they are
                }
            }
            _ => {}
        }
        if let Some((_, text)) = pending.as_mut()
            && t.name != "input"
        {
            text.push_str(&e.text);
        }
    }
    flush(&mut groups, &mut fields, &group);
    for g in &mut groups {
        // A heading that only repeats its fields' own label adds nothing.
        if g["fields"].as_array().is_some_and(|f| f.iter().all(|f| f["label"] == g["title"])) {
            g["title"] = json!("");
        }
        for f in g["fields"].as_array_mut().into_iter().flatten() {
            let lock = LOCKED.iter().find(|(n, _)| f["name"] == *n).map(|(_, why)| *why);
            f["locked"] = json!(lock);
            if f["label"].as_str().is_some_and(str::is_empty) {
                f["label"] = json!(f["name"]);
            }
        }
    }
    groups
}

pub(crate) const INFO_PAGE: &str = "/general/information.html";

/// The Maintenance Information page as sections of label/value rows, plus the
/// supplies it reports as percentages (toner, drum, or ink on inkjet models).
/// Public on the printer: no password needed.
pub(crate) fn maintenance(page: &str) -> Value {
    let (mut sections, mut rows): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
    let (mut title, mut label, mut value, mut in_dd, mut in_h3) = (String::new(), String::new(), String::new(), false, false);
    let mut supplies: Vec<Value> = Vec::new();
    for e in events(page) {
        let (start, name) = (e.start, e.tag.name.as_str());
        match (start, name) {
            (true, "h3") => {
                if !rows.is_empty() {
                    sections.push(json!({ "title": title, "rows": std::mem::take(&mut rows) }));
                }
                (title, in_h3) = (e.text.clone(), true);
            }
            (false, "h3") => in_h3 = false,
            (true, "dt") => label = e.text.trim_end_matches('*').trim().to_string(),
            (true, "dd") => (value, in_dd) = (e.text.clone(), true),
            (false, "dd") => {
                in_dd = false;
                let v = value.trim().to_string();
                // "(65.00%)" under "(% of Life Remaining)" belongs to the row above it.
                let named = if label.starts_with('(') { rows.last().and_then(|r: &Value| r["label"].as_str()).unwrap_or(&label).to_string() } else { label.clone() };
                if let Some(pct) = v.trim_matches(['(', ')']).strip_suffix('%').and_then(|n| n.trim().parse::<f64>().ok()) {
                    supplies.push(json!({ "name": named, "percent": pct }));
                }
                rows.push(json!({ "label": label, "value": v }));
            }
            _ if in_dd => {
                value.push(' ');
                value.push_str(&e.text);
            }
            _ if in_h3 => title.push_str(&e.text),
            _ => {}
        }
        if !start && name == "dt" {
            continue;
        }
    }
    if !rows.is_empty() {
        sections.push(json!({ "title": title, "rows": rows }));
    }
    json!({ "sections": sections, "supplies": supplies })
}

pub(crate) fn page_title(page: &str) -> String {
    let evs = events(page);
    let at = evs.iter().position(|e| e.start && e.tag.attr("id") == Some("pageTitle"));
    at.and_then(|i| evs[i..].iter().find(|e| e.start && e.tag.name == "h2").map(|e| e.text.clone())).unwrap_or_default()
}

/// Walks the printer's menu from the status page and lists every page that has
/// settings this app can show. About 30 pages, a few seconds.
pub(crate) fn crawl_pages(pr: &Printer) -> Result<Vec<Value>, Fail> {
    let mut queue = std::collections::VecDeque::from([STATUS_PAGE.to_string()]);
    let (mut seen, mut pages) = (std::collections::BTreeSet::new(), Vec::new());
    while let Some(path) = queue.pop_front() {
        if seen.len() >= 80 || !seen.insert(path.clone()) {
            continue;
        }
        let Ok(page) = pr.page(&path) else { continue };
        let dir = &path[..=path.rfind('/').unwrap_or(0)];
        for t in tags(&page).into_iter().filter(|t| t.name == "a") {
            let href = t.attr("href").unwrap_or("").split(['?', '#']).next().unwrap_or("");
            let mut full = if href.starts_with('/') { href.to_string() } else { format!("{dir}{href}") };
            while let Some(i) = full.find("/../") {
                let head = full[..i].rfind('/').unwrap_or(0);
                full = format!("{}{}", &full[..head], &full[i + 3..]);
            }
            if full.ends_with(".html") && !full.starts_with("/etc/") && !full.starts_with("/help/") && !full.contains("://") {
                queue.push_back(full);
            }
        }
        if SKIP_PAGES.contains(&path.as_str()) {
            continue;
        }
        let editable = page_fields(&page).iter().flat_map(|g| g["fields"].as_array().cloned().unwrap_or_default()).any(|f| f["locked"].is_null());
        if editable {
            pages.push(json!({ "path": path, "title": page_title(&page), "section": section_of(&path), "disconnects": disconnects(&path) }));
        }
    }
    let order = ["General", "Copy", "Print", "Administrator", "Network", "Wireless", "Other"];
    pages.sort_by_key(|p| (order.iter().position(|s| p["section"] == *s), p["title"].as_str().unwrap_or("").to_string()));
    Ok(pages)
}

/// Checks the page's answers against its own form, then submits like a browser.
pub(crate) fn save_page(pr: &Printer, path: &str, values: &serde_json::Map<String, Value>) -> Result<(), Fail> {
    let page = pr.page(path)?;
    let fields: Vec<Value> = page_fields(&page).iter().flat_map(|g| g["fields"].as_array().cloned().unwrap_or_default()).collect();
    let mut errors = Errors::new();
    let mut changes: Vec<(String, Option<String>)> = Vec::new();
    for (name, v) in values {
        let Some(f) = fields.iter().find(|f| f["name"] == name.as_str()) else {
            errors.insert("form", format!("{name} isn't a setting on this page."));
            continue;
        };
        if f["locked"].is_string() {
            continue;
        }
        let label = f["label"].as_str().unwrap_or(name);
        match f["type"].as_str() {
            Some("checkbox") => changes.push((name.clone(), v.as_bool().unwrap_or(false).then(|| f["value"].as_str().unwrap_or("1").to_string()))),
            Some("select" | "radio") => {
                let v = v.as_str().unwrap_or("");
                if f["options"].as_array().into_iter().flatten().any(|o| o["value"] == v) {
                    changes.push((name.clone(), Some(v.to_string())));
                } else {
                    errors.insert("form", format!("Choose one of the listed options for {label}."));
                }
            }
            _ => {
                let v = v.as_str().unwrap_or("");
                let max = f["max_length"].as_u64().unwrap_or(255) as usize;
                if v.chars().count() > max || v.chars().any(char::is_control) {
                    errors.insert("form", format!("{label} takes up to {max} characters, on one line."));
                } else {
                    changes.push((name.clone(), Some(v.to_string())));
                }
            }
        }
    }
    if !errors.is_empty() {
        return Err(Fail::Invalid(errors));
    }
    let first = fields.first().and_then(|f| f["name"].as_str()).unwrap_or("pageid");
    let mut form = form_with(&page, first).ok_or_else(|| Fail::Refused("This page has nothing to save.".into()))?;
    for (k, v) in changes {
        match v {
            Some(v) => form.fields.insert(k, v),
            None => form.fields.remove(&k),
        };
    }
    let action = match form.action.as_str() {
        "" => path.to_string(),
        a if a.starts_with('/') => a.to_string(),
        a => format!("{}{a}", &path[..=path.rfind('/').unwrap_or(0)]),
    };
    let r = pr.send("POST", &action, &urlencode(&form.fields)).map_err(|e| match e.kind() {
        io::ErrorKind::ConnectionRefused | io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable => Fail::from(e),
        _ => Fail::WentOffline,
    })?;
    if r.status == 302 && r.location.contains("loginerror") {
        return Err(Fail::Password("The printer signed you out. Unlock settings again.".into()));
    }
    match tags(&r.body).into_iter().find(|t| t.attr("class") == Some("errorLabel")) {
        Some(t) => Err(Fail::Refused(format!("The printer refused it: {}", unescape(r.body[t.end..].split('<').next().unwrap_or("").trim())))),
        None => Ok(()),
    }
}

/// `pages`, `page` and `page-save` for one printer; all need the admin password.
pub(crate) fn settings_action(p: &mut Value, action: &str, req: &Value) -> (u16, Value) {
    let mut pr = Printer::new(p["host"].as_str().unwrap_or(""));
    let known = |p: &Value, path: &str| p["pages"].as_array().into_iter().flatten().find(|x| x["path"] == path).cloned();
    let result = pr.login(req["password"].as_str().unwrap_or("")).and_then(|_| match action {
        "pages" => {
            if req["refresh"] == true || !p["pages"].is_array() {
                p["pages"] = json!(crawl_pages(&pr)?);
                let _ = save_printer(p);
            }
            Ok(json!({ "pages": p["pages"] }))
        }
        "page" | "page-save" => {
            let path = req["path"].as_str().unwrap_or("");
            // Only pages from the printer's own menu, never a path from the request.
            let Some(info) = known(p, path) else {
                return Err(Fail::Refused("Open this page from the list of settings.".into()));
            };
            if action == "page-save" {
                let values = req["values"].as_object().cloned().unwrap_or_default();
                save_page(&pr, path, &values)?;
                return Ok(json!({ "ok": true, "disconnects": info["disconnects"] }));
            }
            let page = pr.page(path)?;
            Ok(with_fields(info, json!({ "groups": page_fields(&page) })))
        }
        _ => Err(Fail::Refused("Not found".into())),
    });
    match result {
        Ok(v) => (200, v),
        Err(Fail::Unreachable(msg)) => (502, json!({ "error": msg })),
        Err(Fail::Password(msg)) => (401, json!({ "errors": { "password": msg } })),
        Err(Fail::Refused(msg)) => (422, json!({ "error": msg })),
        Err(Fail::Invalid(e)) => (422, json!({ "errors": e })),
        Err(Fail::WentOffline) => (200, json!({ "ok": true, "note": "The printer went offline to apply the change." })),
    }
}
