<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <img src="assets/logo.svg" alt="Printer Control Center" width="400">
  </picture>
</p>

A small local web app for finding and setting up Brother printers (built on a DCP-1610W) from your phone, instead of typing on its two-line display. Run it on a computer that's on the same Wi-Fi as the printer, or that the printer is plugged into by USB, then open the address it prints on your phone.

It shows the printer's status and toner level, changes which Wi-Fi network the printer joins, sets its IP address (Auto, DHCP or Static), and turns a scanned page into text and a searchable PDF (Thai and English). It works by filling in the printer's own web forms, so it can do what that page can do and nothing more.

**[Use cases](https://th3r-dev.github.io/printer-control-center/)**: every feature as a job, with its command and the docs behind it. **Image:** `docker.io/th33raphat/th3-pcc` (amd64 and arm64).

## Install on a Mac

```sh
cargo install --path .        # the th3-pcc command and service
macos/build-app.sh            # "Printer Control Center.app" with its icon, in /Applications
```

The app is a small launcher: it makes sure the background service is running, then opens the page in your browser. Its icon (`macos/icon.svg`) is the brand mark on the macOS icon grid, built into an `.icns` with the Mac's own `qlmanage`, `sips` and `iconutil`. To start the service at login, load the LaunchAgent `dev.th3r.printer-control-center` (see `macos/`).

**Upgrading from `pcc`:** the binary is now `th3-pcc`. A LaunchAgent installed before the rename still starts the old `~/.cargo/bin/pcc`. Install the new one in its place, then remove the old binary:

```sh
sed "s#__HOME__#$HOME#g" macos/dev.th3r.printer-control-center.plist > ~/Library/LaunchAgents/dev.th3r.printer-control-center.plist
launchctl bootout gui/$(id -u)/dev.th3r.printer-control-center
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/dev.th3r.printer-control-center.plist
rm ~/.cargo/bin/pcc
```

## Run

```sh
cargo run --release              # Open on your phone: http://<this-computer>:8080
cargo run --release -- --port 9000
```

You need Rust 1.85 or newer, and for scan to text, macOS and Tesseract with Thai (`brew install tesseract tesseract-lang`). The release binary is `target/release/th3-pcc` and has the page built in.

```sh
cargo test
```

## Run in a container

The image is Linux (Debian), so it uses ImageMagick, `pdftoppm` and `qpdf` where a Mac uses `sips` and Automator. Its CUPS raster filters stand in for the ones built into macOS.

```sh
podman pull docker.io/th33raphat/th3-pcc:0.2.1   # amd64 or arm64, picked for this machine
podman build --format docker -t th3-pcc .        # or build it; docker format keeps the HEALTHCHECK
```

**On a Linux machine next to the printer** (USB and discovery both work):

```sh
lsusb | grep -i brother                       # Bus 001 Device 005: ID 04f9:… Brother
podman run -d --name th3-pcc --network host \
  --device /dev/bus/usb/001/005 --group-add keep-groups \
  -v th3-pcc:/data --read-only --tmpfs /tmp \
  --cap-drop=ALL --security-opt=no-new-privileges th3-pcc
```

- `--network host`: printer discovery uses mDNS multicast, which doesn't cross a bridge network. Don't run avahi inside the container.
- `--device`: pass only the printer's node. It must exist when the container starts, so if the printer is replugged (its device number changes), restart the container. The host user needs read and write access to the node: it's usually group `lp`, which `--group-add keep-groups` carries into a rootless container.
- `/data` holds saved printers (`/data/config`) and scans (`/data/Documents/Scans`).
- Commands: `podman exec th3-pcc th3-pcc status -p usb`.

**On a Mac** a container can't reach the USB cable: Podman's VM (libkrun) has no USB passthrough. Use it only for a printer on Wi-Fi, added by address:

```sh
podman run -d --name th3-pcc -p 8080:8080 -v th3-pcc:/data --read-only --tmpfs /tmp \
  --cap-drop=ALL --security-opt=no-new-privileges th3-pcc
podman exec th3-pcc th3-pcc add --host 192.168.1.50
```

Differences from the Mac app:
- Plain-text files print Thai with each tone mark in its own column, because CUPS's `texttopdf` can't shape Thai. PDFs, images and Print a pattern print Thai correctly.
- Save to a Google Drive folder isn't available: it finds folders through Google Drive for desktop on the Mac.

## From the terminal

`th3-pcc` with no command starts the web app. Every other command does one job and exits:

```sh
th3-pcc printers                       # saved printers and their ids
th3-pcc discover                       # printers on the network and USB
th3-pcc add brn001122334455            # save one from discover (or: add --host 192.168.1.50)
th3-pcc status -p usb                  # the printer's screen and toner
th3-pcc print handover.pdf -c 2 -p usb # 2 copies; --pages 1-3, --paper A4, --toner-save
th3-pcc copy -p usb                    # scan the glass and print it
th3-pcc scan -p usb --format pdf,xlsx  # scan, read the text, save the files
th3-pcc jobs -p usb                    # what the printer and the web app are doing
```

- `-p` takes a printer id or its start (`usb`, `brn`). Set `TH3_PCC_PRINTER=usb` to skip it. With one saved printer it's never needed.
- When the web app is running on this computer (port 8080, or `--port`), commands go through it, so the page and the terminal never fight over the printer. When it isn't, the command does the same work itself.
- `--json` prints the API's reply. Exit codes: 0 done, 1 the printer or the API said no (the reason is on stderr), 2 a usage problem.

## Using it

1. **Add a printer:** choose the brand (Brother), then the series (DCP, HL or MFC). The app scans the network and this computer's USB ports and lists the printers it finds; pick yours. A printer on both shows up twice, once per connection.
2. Each printer you add is saved as **one file on this computer**: `~/.config/printer-control-center/printers/<id>.json` (or under `$XDG_CONFIG_HOME`). It holds the name, model and address, never the admin password. Remove printer deletes the file and doesn't touch the printer.
3. Open a printer to see its **status** and toner level.
   - **Print a pattern:** under Print, type some words, pick Diagonal, Rows, Large or Dense and Light or Dark, and press Print… The words are tiled across a whole A4 page like a watermark. The page draws it in your browser, so nothing you type is saved.
4. **Scan to text:** scan a page with Brother iPrint&Scan or Image Capture, choose the file, and press Read text. You get the text to copy and a searchable PDF. This runs on the computer and doesn't need the printer's password.
5. **Unlock settings** with the printer's admin password to change its **Wi-Fi** or **Network** settings. The page keeps the password in memory only.
   - A static IP change updates the printer's file, so the app follows it to the new address.
   - After a Wi-Fi or DHCP change, use Add a printer → Scan again to find it. A scan also updates the address of printers you've already saved.
6. If you get locked out, use the printer's buttons. The cheat sheet on each printer's page and [docs/MANUAL.md](docs/MANUAL.md) cover them.

## Every printer setting, without the printer's buttons

The printer's web pages are its settings menu. Instead of hard-coding them, the app walks that menu once and builds each page's form as you open it: labels from the page's own text, choices from its own lists, current values from the printer. If a newer firmware adds a setting, it shows up with no code change. On a DCP-1610W that's 20 pages:

- **General:** Auto Power Off, Contact & Location, Replace Toner
- **Copy:** quality, brightness, contrast, ID Copy
- **Print:** print settings, Tray (paper type and size)
- **Network:** Protocol, IPP, LPD, SMTP, SNTP, Web Services, mDNS
- **Wireless:** Wi-Fi, TCP/IP, IPv6, NetBIOS, Node Name

Guard rails:

- **Left out:** pages that reset or print, status-only pages, and the IP filter, which can lock you out.
- **Locked:** three settings the app itself needs stay on: Web Server, Network Scan and mDNS.
- **Warned:** pages that briefly take the printer off the network are marked.
- **Checked:** every answer is matched against the page's own options and lengths before it's sent, and only pages from the printer's own menu can be opened.

## When the scanner is busy

The scanner answers "busy" for a few seconds after any scan ends, so the app retries for up to 30 s before giving up. If it's still busy, the error says why, as far as anyone can tell:

- **The printer's screen:** for example "Stack Copies:01" when someone is copying at it.
- **This app's own jobs:** what is running and which device asked for it. While anything runs, the status card shows it on a "Now:" line.
- **Neither:** someone at the printer or another computer has the scanner.

## Pages the right way up

Pages put on the glass sideways or upside down are turned before their text is read. The app reads a small copy of the page at 0°, 90°, 180° and 270° and keeps the angle with the highest average word confidence, using the word count only to break a tie. Word count alone rewards garbage on sideways pages.

- **Upright pages:** a page that already reads well upright stops after the first try, adding about a second.
- **Turned pages:** the other three angles are read in parallel.
- **What's turned:** the turned image is what goes into the PDF, the tables, the images and the preview.
- **Batches:** in a many-page batch this happens on the background OCR thread, so the next sheet's scan isn't slowed down.
- **Turning it off:** use the switch, or `auto_rotate: false` (`auto_rotate=0` for uploads).

## Scanning many pages

The DCP-1610W has a flatbed only, with no document feeder, so every sheet is placed by hand. A batch removes the trip to the computer for each sheet:

1. Start a batch: resolution, mode, language and output files, the same choices as one page. Each page is saved in every format you ticked as soon as its text is read. A PDF can be **one PDF for the whole batch** or **one PDF per page**.
2. The app scans, waits a few seconds while you swap the sheet, then scans again. You can also press Space to scan, P to pause, or undo the last page. Pause works mid-scan: the page finishes, then the batch waits. **Stop this scan** (Esc) cuts the page off: the app stops taking its data, the printer abandons it, and the page isn't kept.
3. **Same-sheet guard:** if a scan matches the page before (you didn't swap the sheet), it isn't added, and the batch pauses.
4. **Background OCR:** each page's text is read on its own thread while the next sheet scans. Pages are joined with macOS's built-in PDF joiner, and the text layer of every page is kept.
5. **Finish saves in the background.** It returns at once, so the scanner is free for the next batch. **Background work** under the Scan tab lists this printer's batches: saving (text read for n of m), saved (with its files to view), couldn't save, or stopped because the app restarted while saving. **Try again** carries on: a page whose text was never read is read then, so pages scanned before a restart aren't lost. Batches stay listed for a day, or until removed.

At 300 dpi a sheet takes about 13 s to scan plus however long you take to swap it.

## Wi-Fi and USB together

When a printer saved from the network is also plugged in by USB, scans, batches, copies, prints and resolution checks go over the cable automatically. Status, toner levels and settings stay on Wi-Fi.

This keeps large scans (about 8 MB a page at 300 dpi, 34 MB at 600) off 2.4 GHz Wi-Fi. A Mac's Bluetooth shares that band and its antenna, and heavy 2.4 GHz traffic makes Bluetooth headphones crackle and drop out.

The two connections are matched by serial number: the "Serial no." on the printer's web page is hashed the same way as the USB key (`brother_netscan::usb::key_of`). If the cable is unplugged, everything goes back to Wi-Fi.

## Scan and print (copy)

Put a page on the glass and press **Scan and print** in the Print tab. The app scans it in gray and prints it straight away, over Wi-Fi or USB. It works like the printer's Copy button, with more options:

- **Copies:** 1 to 99.
- **Paper:** any size the printer takes.
- **Quality:** Standard (300 dpi) or Fine (600 dpi).
- **Toner save.**
- **Turn the page upright first** (off by default, because it adds a few seconds).

The scan is tagged with its real DPI, so the copy comes out at the page's real size. Like printing, it refuses early if the printer's screen shows an error. A preview of the copied page appears under the button.

## Printing, without a driver

Printing doesn't need a driver. You drop a file on the page, and macOS's built-in `cupsfilter` turns it into 600 dpi pages. [brother-print](https://github.com/th3r-dev/brother-print) encodes those pages in Brother's own format; its output is byte-for-byte identical to the brlaser driver's. The job then goes straight to the printer on port 9100, or down the USB cable. Before sending, the app checks the printer's status and refuses if the printer is showing an error such as no paper.

## Supplies

Status reads the printer's Maintenance Information page, so toner, drum, or ink on inkjet models are shown as the printer's real percentages, along with the page counter, pages scanned and jam counts. No password is needed.

## Printers on USB

A Brother printer plugged into this computer by USB works like one on the network for scanning and printing. [brother-netscan](https://github.com/th3r-dev/brother-netscan)'s `usb` feature does the USB part, with libusb built in, so nothing needs installing.

- **Adding it:** Add a printer lists it next to the network printers, shown as "on USB · cable to this computer". Its file is `usb-<key>.json`. The key is a short hash of the printer's USB serial number; the serial itself is never stored or shown. The file has `host: "usb"`, `transport: "usb"` and `usb_key` in place of an address.
- **Scanning:** one page, many pages and Reload resolutions use the same code as the network, over the printer's scanner interface. Checking resolutions takes about 2 s over USB instead of about 25 s. A busy scanner is retried for 30 s, like on the network. On a Mac, only one program can use the scanner at a time, so Image Capture or a Brother driver holding it makes the app report "busy".
- **Printing:** the same Print tab and `/print` call. The job goes down the cable instead of to port 9100, after the same check for an error on the printer.
- **Status:** read with PJL and the USB printer port status, about 1 s:
  - **Screen text** is PJL `INFO STATUS` `DISPLAY`, for example "Toner Low".
  - **Page counter** is PJL `INFO PAGECOUNT`. It shows in the Status card and as `page_count` and a `maintenance` row.
  - **Toner:** USB doesn't report a toner level, so `supplies` is empty and the Status card says so.
  - **Level** comes from the PJL `CODE` and the port status byte:

    | Level | When |
    |---|---|
    | `error` | the port status shows paper empty or its error bit; or a 4xxxx code (paper out, jam, cover open) |
    | `warning` | 102xx and 103xx (Brother's warnings, for example 10209 Toner Low); 3xxxx |
    | `ok` | 100xx and 101xx: 10001 ready, 10006, and busy states such as warming up or printing |
    | `unknown` | no code, or one outside these ranges |
  - **Taking turns:** status calls and print jobs from this app take turns on the printer interface. A status check during a long print waits up to 5 s, then answers 503 until the job is sent.
- **Settings don't work over USB.** The settings pages are the printer's web pages, which it only serves on the network. Settings, Wi-Fi, IP address, settings pages and by-address answer `422 {"error": "Settings need the printer on Wi-Fi: its settings pages aren't available over USB."}`, and the Settings tab says the same. To change settings, join the printer to Wi-Fi with its buttons and add it again from the network.

## Output files and Save to

Each scan is saved as `scan-YYYYMMDD-HHMMSS.<format>` and never overwrites an existing file.

- **Formats.** Tick as many as you like. One scan then saves several files that share one name, for example `scan-20261127-140501.pdf` and `scan-20261127-140501.xlsx`:
  - **PDF**, searchable, the default.
  - **XLSX and CSV** hold the read text as a table: each line of text is a row, and wide gaps split it into columns. CSV includes a byte-order mark so Excel shows Thai correctly.
  - **TSV** is Tesseract's own word data: one row per page, block, paragraph, line and word, with columns `level page_num block_num par_num line_num word_num left top width height conf text`.
  - **JPEG, PNG, HEIC and TIFF** are the scanned image, tagged with its real DPI.
- **Save to** is set per printer and kept in that printer's file:
  - **A folder in your home folder.** The default is `~/Documents/Scans`. Folders outside your home folder are refused, because anyone on the network can open the page.
  - **A Google Drive folder link.** The app finds that folder through Google Drive for desktop (its `.shortcut-targets-by-id` folder and the `com.google.drivefs.item-id#S` attribute). It saves there, and Drive uploads the file. A folder someone else shared with you has to be added to My Drive first (Organize → Add shortcut → My Drive). No Google sign-in or API keys are needed.

## Code

| File | Holds |
|---|---|
| `src/main.rs` | the module list and `main()` |
| `src/cli.rs` | the `th3-pcc` commands, sent to the running web app or run in-process |
| `src/api.rs` | the web server, `route()` and `dispatch()`, the one entry point for every API call |
| `src/printer.rs` | the printer's own web pages: HTML parsing, input checks, its HTTP client |
| `src/discover.rs` | mDNS and USB discovery |
| `src/store.rs` | saved printer files |
| `src/settings.rs` | every settings page, walked from the printer's menu |
| `src/print.rs` | printing and copying |
| `src/scan.rs` | scanning, OCR, output formats and Save to |
| `src/batch.rs` | many-page batches |
| `src/jobs.rs` | what the printer and the app are doing |
| `src/image.rs` | image and PDF tools: `sips` and Automator on a Mac, ImageMagick, `pdftoppm` and `qpdf` on Linux |
| `src/tests.rs` | the tests for all of the above (the CLI's own are in `cli.rs`) |

## API

| Call | Body | Returns |
|---|---|---|
| `GET /api/printers` | — | `{printers: [P]}` saved printers |
| `POST /api/printers/by-address` | `{host}` | `{printer: P}` when a Brother web page answers at that IPv4 address; for when the network scan can't see the printer |
| `GET /api/discover` | — | `{printers: [P]}` printers on the network and on USB (about 3 s) |
| `POST /api/printers` | `{id}` from the latest scan | `{printer: P}` and writes its file |
| `DELETE /api/printers/<id>` | — | `{ok}` and deletes its file |
| `GET /api/printers/<id>/status` | — | `{host, lcd, level, toner, supplies, maintenance}`; for a USB printer also `{transport: "usb", code, page_count, supplies_note}`, with `supplies: []` and `toner: null` |
| `POST /api/printers/<id>/settings` | `{password}` | `{wifi:{ssid}, network:{method, ip, mask, gateway}}` |
| `POST /api/printers/<id>/wifi` | `{ssid, passphrase, password}` | `{ok}` |
| `POST /api/printers/<id>/network` | `{method, ip, mask, gateway, password}` | `{ok, host?}` |
| `GET /api/printers/<id>/scan-options` | — | `{gray: [{dpi, scanned}], color: [...]}`: resolutions the scanner really accepts, asked once (about 25 s) and kept in the printer's file |
| `POST /api/printers/<id>/scan-options` | — | asks the scanner again |
| `POST /api/printers/<id>/scan` | `{dpi, mode, lang, formats: ["pdf", "xlsx", …]}` | `{text, dpi, scanned, width, height, saved_to, files: [{format, file, download}]}`: scans the page on the glass, reads its text at the real DPI and saves the chosen format to the printer's Save to place |
| `GET /api/printers/<id>/save-to` | — | `{kind, path, label, link}` where scans are saved |
| `POST /api/printers/<id>/save-to` | `{target}` | a folder in your home folder, or a Google Drive folder link synced by Google Drive for desktop |
| `POST /api/printers/<id>/pages` | `{password, refresh?}` | `{pages: [{path, title, section, disconnects}]}`: every settings page on the printer, found by walking its menu (about 40 s, then kept in the printer's file) |
| `POST /api/printers/<id>/page` | `{password, path}` | `{title, section, disconnects, groups: [{title, fields: [{name, label, type, value, options, checked, max_length, locked}]}]}` |
| `POST /api/printers/<id>/page-save` | `{password, path, values: {name: value}}` | `{ok, disconnects}`; values are checked against that page's own choices and lengths |
| `POST /api/printers/<id>/print?copies=1&pages=1-3&paper=A4&toner_save=0&name=<file name>` | the file itself (PDF, JPEG, PNG, TIFF, HEIC, plain text) | `{ok, sheets, copies, paper, name}`; refuses with 409 when the printer shows an error |
| `POST /api/printers/<id>/copy` | `{copies, paper, dpi, toner_save, auto_rotate}` | `{ok, sheets, copies, paper, dpi, scanned, rotated, preview}`: scans the glass and prints it |
| `POST /api/printers/<id>/batch` | `{action: start\|scan\|status\|undo\|finish\|remove, batch, dpi, mode, lang, formats, combine}` | start → `{batch}`; scan → `{page, pages, duplicate}`; status → `{pages, ready, files, errors}`; finish → `{queued, pages}` and saves in the background; remove → `{removed}` |
| `GET /api/printers/<id>/batch` | — | `{batches: [{batch, state: open\|saving\|saved\|failed\|interrupted, started, pages, ready, files, errors, error, saved_to}]}`, newest first |
| `GET /api/batch/<batch>/combined.pdf` | — | the joined PDF |
| `GET /api/batch/<batch>/<page>.<format>` | — | one page's output file, e.g. `3.xlsx`; `<page>.table` is its line table as JSON rows |
| `GET /api/printers/<id>/jobs` | — | `{lcd, level, jobs: [{kind, from, seconds}]}`: what the printer's screen says and this app's running scans, resolution checks and prints |
| `POST /api/ocr?lang=tha+eng&format=pdf&printer=<id>` | the file itself (JPEG, PNG, HEIC, TIFF, PDF) | same as scan: `{text, format, file, saved_to, download}` |
| `GET /api/ocr/<n>.<format>` | — | the latest output file; `<n>.table` is its line table as JSON rows. Files are sent `inline`: the page previews them in a dialog and offers no downloads, since they're already in Save to |

`P` is `{id, name, brand, model, series, host, supported, saved, file}`. A USB printer has `id: "usb-<key>"`, `host: "usb"`, `transport: "usb"` and `usb_key`; its `settings`, `wifi`, `network`, `pages`, `page` and `page-save` calls answer `422 {error}`, and so does `by-address` with `host: "usb"`. Errors: `401 {errors:{password}}`, `422 {errors:{field: message}}` or `{error}`, `404 {error}`, `502 {error}` when the printer can't be reached.

Printers are found with a one-shot mDNS query for `_pdl-datastream`, `_ipp` and `_printer` services; brand, model and series come from each printer's TXT record. A printer can only be added from the server's latest scan, so nobody can point the app, and the password typed into it, at another address.

## Limits

- **Status and settings work with Brother only.** Other brands show up in the scan but can't be configured. Built and tested against a DCP-1610W with 2014 firmware. Form field codes such as `B4aa` come from its pages, so other Brother models may use different ones.
- **Toner level is approximate.** It's read from the height of the toner bar on the printer's page. Adjust `TONER_FULL_PX` in `src/printer.rs` after fitting a new cartridge.
- **Scan to text reads one page per file**, and only the first page of a PDF. The printer has a flatbed, so each scan is one page anyway. It keeps only the latest PDF.
- **Scanning from the printer** uses [brother-netscan](https://github.com/th3r-dev/brother-netscan) over Brother's own protocol (TCP 54921, or the same protocol over USB). No paper and no driver needed. Only the resolutions the scanner accepts are offered; Tesseract gets the scan's real DPI.
- **USB** is tested on a DCP-1610W from a Mac: find, status, resolutions and a scan through the app. Printing over USB through the app hasn't been tried on the printer yet. The toner level isn't available over USB. The build links libusb (LGPL-2.1-or-later) statically, which fits the GPL that brother-print already brings.
- **Printing needs the sibling `brother-print` crate** ([brother-print](https://github.com/th3r-dev/brother-print), GPL-2.0-or-later, a Rust port of brlaser). Because of it, a build of this app that you share is covered by the GPL.
- **Security.** The server answers anyone on the same network, but settings still need the printer's admin password. See [Known firmware weakness](docs/MANUAL.md#known-firmware-weakness) for why the printer's password alone isn't a strong lock.

## Releases

Push a tag `vX.Y.Z` on `main` that matches `Cargo.toml` and has a section in [CHANGELOG.md](CHANGELOG.md):

- `release.yml` builds the image on a native amd64 runner and a native arm64 runner.
- Each image runs `scripts/smoke.sh` before anything is pushed.
- The merge step publishes `X.Y.Z`, `X.Y` and `latest` as one multi-arch tag, then creates the GitHub release.
- `pages.yml` deploys `site/`.
- Running `release.yml` by hand is a dry run: it builds and tests, and pushes nothing.
- To roll back `latest`, run `release.yml` again on the previous tag.

Docker Hub access comes from the `DOCKERHUB_TOKEN` secret of the `release` environment.

## Credits

- Icons: [Font Awesome Free](https://fontawesome.com) by Fonticons, Inc., CC BY 4.0 (icons) and MIT (code), inlined as SVG.

## License

GPL-2.0-or-later (see `LICENSE`). Printing comes from [brother-print](https://github.com/th3r-dev/brother-print), a GPL port of brlaser, so the whole app, and the container image, are under the GPL. The image's source is this repository at the commit in its tag.
