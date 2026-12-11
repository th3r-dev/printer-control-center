# Changelog

## [Unreleased]

## [0.3.0]

- **Join Wi-Fi over USB.** A "Connect it over USB" form on the Add-a-printer screen, `th3-pcc wifi "<network>" "<password>"`, and `POST /api/wifi-usb` connect a USB-connected printer to a 2.4 GHz WPA/WPA2 network, without the printer's panel or Brother's installer. It writes the network name and key as Brother `OBJBRNET` objects over the USB printer interface, switches the interface to DHCP, restarts the radio, and waits for a lease. Verified on a DCP-1610W moving from a link-local address to a real DHCP lease.
- **Find a saved printer at its new address.** A saved network printer whose stored address stops answering is looked up again by its mDNS name and re-saved, so it keeps working after DHCP or a network change moves it.
- Site: each use case plays as a short LCD walkthrough, with its step highlighted, a Pause button, and reduced motion respected.
- Site: "Which printers" table (tested, expected, not yet) and the release evidence, including what isn't covered yet.

## [0.2.1]

- **Image for amd64 and arm64.** `docker.io/th33raphat/th3-pcc` is now one tag for both. A `v*` tag builds each platform on its own native GitHub runner, smoke-tests it, and only then publishes `X.Y.Z`, `X.Y` and `latest`.
- **Linux checked on every PR.** CI builds the image on amd64 and arm64 and runs `scripts/smoke.sh`, which checks:
  - the container starts as non-root;
  - `th3-pcc health` and `--version` work;
  - `cupsfilter` makes CUPS raster from Thai and English text;
  - Tesseract has Thai and English.
- **Use-case site** at https://th3r-dev.github.io/printer-control-center/. It shows every feature as a job, with the terminal command and the docs it rests on (Brother, CUPS, Tesseract, Podman, the mDNS RFCs). `scripts/check_site.py` keeps it in step with this README.
- GitHub Actions are pinned to commit SHAs.

## [0.2.0]

- `th3-pcc` CLI, project split into modules, Print a pattern, Linux container image, GPL-2.0-or-later.
