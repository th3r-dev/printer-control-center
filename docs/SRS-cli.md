# SRS: th3-pcc — module layout, command line and Print text

## 1. Purpose
Printer Control Center (PCC) is a small local web app that drives a Brother printer (built on a DCP-1610W) over Wi-Fi or a USB cable. All of it lives in one 3,100-line `src/main.rs`, and the only way to use it is its web page. Printing a PDF from the terminal took a hand-written `curl` call to the running server, and the first try went over Wi-Fi to a printer that only answered on USB.

The question: **can the terminal drive the printer with the same code, the same printer state and the same connection choice as the page**, from a short command (`th3-pcc print file.pdf --copies 2`), while the code is split into modules by job? The risky part isn't the split. It's two programs (the page's server and a CLI run) touching one printer, the USB device in particular, without stepping on each other. The answer is that the CLI never touches the printer itself while the server is up: it hands the call to the server.

A second, separate ask: the page gets a **Print text** card, so you can type a phrase (such as "ตัวอย่าง DRAFT") and get it printed large on one page. Nothing typed is stored in the repo or on disk.

### Glossary
- **Printer**: a saved printer, one JSON file under `~/.config/printer-control-center/printers/<id>.json`. One physical printer on both Wi-Fi and USB is saved twice: `brn…` (Wi-Fi, named after its mDNS host) and `usb-…` (the USB cable, keyed by a hash of its serial number).
- **Id**: the file name without `.json`, such as `brn001122334455` or `usb-0a1b2c3d4e5f`.
- **The page / the server**: `index.html`, served by `th3-pcc serve` on port 8080, and the HTTP API behind it.
- **Discovery**: finding printers on the network (mDNS) and on USB. **Scan**: the scanner reading the page on the glass (the flatbed).
- **Dispatch**: the one function that turns (method, path, query, body) into an API reply. Both the HTTP server and the in-process CLI call it.

## 2. Scope
- In scope
  - Split `src/main.rs` into one module per existing `// ---` section. Logic moves, it doesn't change.
  - Rename the binary `pcc` → `th3-pcc` in Cargo.toml, the README, the macOS app launcher and the LaunchAgent, with migration steps for an installed LaunchAgent.
  - Subcommands: `serve`, `printers`, `discover`, `add`, `remove`, `status`, `print`, `copy`, `scan`, `jobs`.
  - The CLI calls the running server when one answers on localhost, and runs dispatch in-process only when none does.
  - The page's Print text card: typed text drawn on an A4 canvas in the browser, then printed through the existing print endpoint.
- Out of scope
  - Settings, Wi-Fi and network changes, and Save to from the CLI (these need the admin password).
  - Batch scans from the CLI, `--all` and fleet printing, shell completions and Homebrew packaging.
  - Deferred, not refused: a CLI client for a server on another machine. `call()` is the seam for it (§6 A7).
  - Print text from the CLI, which needs a text renderer outside the browser. Deferred.

## 3. Background / Prior Art
- `clap` (derive) is the standard Rust argument parser. It gives `--help`, typo suggestions, `env` fallbacks and `try_parse_from` for tests.
- Every API call already goes through `route()`, with `print_job()` and the OCR upload handled in `handle()`. Moving that body into one `dispatch()` gives the CLI exactly the HTTP path's checks.
- In-process state the server holds (`JOBS`, `BUSY`, `STOPS`, the USB lock `USB_PRINTER_IF`, `App.last_scan`) can't be shared with a second process. Talking to the one process that owns them is the standard answer (the Docker CLI and daemon split).
- Canvas `measureText` plus `toBlob('image/png')` renders any system font the browser has, Thai included, at a fixed pixel size. A4 at 300 dpi is 2480 × 3508 px, and the print endpoint already takes PNG.
- Pitfalls: `pcc` is also the Portable C Compiler; the installed LaunchAgent and the macOS app call the binary by full path.

## 4. Functional Requirements
- FR-1: `th3-pcc` with no subcommand, and `th3-pcc --port N`, shall start the web server as `pcc --port N` did.
- FR-2: `th3-pcc serve [--port N]` shall start the web server on port N (default 8080).
- FR-3: `th3-pcc printers` shall list each saved printer on one line: id, model, connection (`usb` or the IP address) and name.
- FR-4: `th3-pcc discover` shall list the printers found on the network and USB, marking the saved ones.
- FR-5: `th3-pcc add <id>` shall run a discovery and save that printer. `th3-pcc add --host <IPv4>` shall add one by address.
- FR-6: `th3-pcc remove <printer>` shall delete that printer's saved file.
- FR-7: `--printer <p>` shall resolve to the saved printer whose id equals p, or the only one whose id starts with p (so `--printer usb` picks the USB printer). Without `--printer`, the only saved printer is used. No match, or more than one, exits 2 and lists the ids.
- FR-8: `TH3_PCC_PRINTER` shall stand in for `--printer` when the flag isn't given.
- FR-9: `th3-pcc status` shall print the printer's screen text, its state (ok, warning or error) and the toner percentage.
- FR-10: `th3-pcc print <file> [--copies N] [--pages R] [--paper P] [--toner-save]` shall print the file and report sheets and copies. A missing or unreadable file exits 2 before any printer is contacted.
- FR-11: `th3-pcc copy [--copies N] [--paper P] [--dpi D] [--toner-save]` shall scan the glass and print it.
- FR-12: `th3-pcc scan [--dpi D] [--mode gray|color] [--lang L] [--format F,...]` shall scan and print where each file was saved.
- FR-13: `th3-pcc jobs` shall print the printer's screen text and the server's running jobs. With no server, it prints the screen text and says no server is running.
- FR-14: `--json` shall print the API reply exactly as the HTTP API returns it.
- FR-15: Exit codes: 0 on success, 1 when the printer or the API refuses (a non-2xx reply, with its `error` or `errors` on stderr), 2 for usage errors (bad arguments, no or an ambiguous printer, a missing file).
- FR-16: Each CLI call shall go to `http://127.0.0.1:<port>` when a PCC server answers there (port from `--port`, default 8080), and otherwise run the same `dispatch()` in-process. The server and the CLI never both hold the printer.
- FR-17: The page shall have a Print a pattern card: a Words box, four pattern tiles that each preview the typed words (Diagonal, Rows, Large, Dense), a Light/Dark shade, and a live page preview. Print… draws the pattern on a 2480 × 3508 canvas (A4 at 300 dpi), tags the PNG as 300 dpi so it prints at exactly A4, and opens the normal print dialog with it (copies, paper and toner save as for any file). The words aren't saved anywhere.

## 5. Non-Functional Requirements
- NFR-1: The HTTP API's behaviour stays the same: every existing test passes, with only `use` paths changed.
- NFR-2: `cargo clippy --all-targets -- -D warnings` stays clean (CI gate).
- NFR-3: `src/main.rs` holds only the CLI and stays under about 300 lines. No module goes over about 900.

## 6. Assumptions
- A1: The binary is `th3-pcc` (the user suggested the name). An installed LaunchAgent keeps running the old `~/.cargo/bin/pcc` until it's reinstalled; the README gives the steps. The old binary isn't deleted.
- A2: The CLI covers the everyday jobs. Password-gated settings stay on the page.
- A3: `clap` is worth one dependency, compared with hand-parsing ten subcommands with no `--help`.
- A4: The tracker is GitHub Issues (user choice).
- A5 (changed by council, Contrarian): it was "in-process, the printer serialises its jobs". Now the CLI talks to the running server first (FR-16), so one process owns the USB lock, the job list and the busy guards. In-process runs happen only when no server is up.
- A6: The modules stay in the binary crate, with no `lib.rs`.
- A7 (council, Expansionist, accepted in part): printer resolution and `call()` are one function each, so a remote-server mode can be added later. Rejected: freezing `--json` and the exit codes as a versioned public contract, which is premature for a one-household tool. `--json` mirrors the HTTP API, so it is as stable as that API.
- A8 (council, First Principles, rejected): split the work into a print-only phase 1 and a phase 2. The user asked for the layout rework, so both ship together. The Executor's build order keeps them separable: CLI first on the monolith, then the split one module at a time, with tests green at each step.
- A9 (council, Outsider, accepted): added the glossary, the exit-code table (FR-15) and the `--printer usb` prefix rule (FR-7).
- A10 (blind review): the HTTP layer adds checks outside `route()` (body size limit, client address, print and OCR uploads). FR-16's `dispatch()` holds them, so the in-process path runs them too.
- A11 (blind review): `new_ocr_job` ids are per process, so two processes writing to one temp dir could collide. FR-16 means there's never more than one writer while the server is up.
- A12 (user, mid-run): the user asked for a full-page watermark pattern with a choice of styles instead of one centred line. Print a pattern renders in the browser, so it uses the phone's or the Mac's Thai fonts, and the repo holds no wording.

## 7. Success Criteria
- Automated (`cargo test`, CI): clap parse tests for FR-1, FR-2 and FR-8; resolution tests for FR-7 (exact, prefix, ambiguous, none); exit-code mapping for FR-15; FR-10's missing file exits 2; `call()` falls back to in-process when no server answers (FR-16); dispatch serves `GET /api/printers` the same way in both paths.
- Manual on the real DCP-1610W, recorded in the PR: `th3-pcc print <pdf> --printer usb` while the LaunchAgent server is running (FR-16 path), `th3-pcc status`, `th3-pcc jobs`, and Print a pattern from the page with "ตัวอย่าง DRAFT" giving one full A4 page.
- `src/main.rs` under 300 lines. `th3-pcc --help` lists every subcommand.

## 8. Council Review
- **Agrees:** in-process A5 was the weak point. A fresh CLI process shares none of the server's state (job list, busy guards, USB lock), so FR-13 could pass while showing nothing, and the page and CLI could fight over the USB device. The exit codes clashed (FR-7 used 2, FR-15 used 1), and `--printer usb` didn't fit FR-7.
- **Clashes:** First Principles said ship the CLI alone first, and the Executor said build the CLI first, then split. The spec took the Executor's order inside one change, because the user asked for both. Expansionist wanted `--json` frozen as a contract, and the reviewers called it gold-plating; the spec keeps it as a mirror of the API (A7).
- **Blind spots:** checks living in `handle()` rather than `route()` would be skipped by an in-process CLI (A10); OCR temp ids can collide across processes (A11); the motivating wrong-connection incident wasn't tested, and is now a manual criterion run over USB with the server up.
- **Verdict:** the CLI is a client of the running server, with in-process dispatch as the fallback, and one `dispatch()` shared by both paths so they can't drift.
- **First move:** extract `dispatch()` from `handle()` and write the clap structs with `try_parse_from` tests.

## 9. Result
| Requirement | Status | Proof |
|---|---|---|
| FR-1, FR-2, FR-8 | Pass | `cli::tests::no_command_serves_on_the_old_flag`, `print_takes_its_options_and_global_flags_anywhere` |
| FR-3, FR-9, FR-13 | Pass | run against the server and in-process on the DCP-1610W over USB |
| FR-4, FR-5, FR-6, FR-11, FR-12 | Built, not run on hardware | same `call()` path as FR-3; `discover`/`add` change saved files, copy and scan need a page on the glass |
| FR-7 | Pass | `printer_resolves_by_id_prefix_or_the_only_one`, plus a real run with no `--printer` exiting 2 |
| FR-10 | Pass | missing file exits 2 (test); a bad option reaches the server and comes back exit 1. No sheet printed through the CLI (toner low). |
| FR-14, FR-15 | Pass | `exit_codes_and_refusals`, real runs |
| FR-16 | Pass | `falls_back_to_this_process_when_no_web_app_answers`; real `jobs` run shows the server's list vs the in-process note |
| FR-17 | Pass | browser run: no page errors, PNG 2480 × 3508 at 300 dpi; one Diagonal page of "ตัวอย่าง DRAFT" printed over USB |
| NFR-1, NFR-2 | Pass | 22 existing tests unchanged in `src/tests.rs`; clippy `-D warnings` clean |
| NFR-3 | Pass | `main.rs` 42 lines, largest module `scan.rs` 667 |
