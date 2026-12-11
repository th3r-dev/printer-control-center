# SRS: PCC 0.2.1 — multi-arch image releases and a use-case site

## 1. Purpose
PCC (Printer Control Center, binary `th3-pcc`) is a local web app and CLI for Brother printers. It discovers printers on the LAN and on USB, shows status and toner, changes printer settings, scans with OCR (Thai and English), and prints without a driver. 0.2.0 ships as an arm64-only image pushed by hand from one Mac.

Two questions, in order:

- (a) **Gating:** does the Linux build actually work on both amd64 and arm64? The image has never been built or started on amd64, and Linux CI has never run it. Answered by the CI `container` job (FR-5) on every PR. No tag or secret needed.
- (b) **Repeatable:** can a tag push alone publish that image for both architectures, along with a public page showing every PCC feature as a job someone wants done, each pointing to the external doc it rests on?

## 2. Scope
- In scope
  - `ci.yml` job `container`: build the image natively on amd64 and arm64, start it, and run a Linux smoke test (FR-5).
  - `release.yml`: on a `v*` tag, run the same smoke test per platform, push by digest, merge into one multi-arch tag on Docker Hub, and create the GitHub release. `workflow_dispatch` runs it as a dry run that pushes nothing.
  - `pages.yml` plus `site/index.html`: a static use-case page, deployed on a `v*` tag so it never describes unreleased features.
  - `scripts/check_site.py`: every README feature section has a use case on the site, and each use case has an external `https` link. `--online` also fetches each link.
  - Version 0.2.1 in `Cargo.toml` and `Cargo.lock`, a `CHANGELOG.md`, README links.
- Out of scope
  - GHCR mirror, `compose.yaml`, cosign signing, SBOM page. Deferred.
  - A use-case data file feeding in-app help or a Thai site. Deferred. The single HTML file doesn't rule this out later.
  - Testing a real printer from Linux in CI. Hardware can't be reached from GitHub runners (see §7).

## 3. Background / Prior Art
- Docker's multi-platform guide: one runner per platform, `push-by-digest=true`, then `docker buildx imagetools create` in a merge job ([docs.docker.com](https://docs.docker.com/build/ci/github-actions/multi-platform)).
- GitHub's free arm64 hosted runners for public repos, label `ubuntu-24.04-arm` ([changelog, GA 2025-08-07](https://github.blog/changelog/2025-08-07-arm64-hosted-runners-for-public-repositories-are-now-generally-available/)). Native runners avoid compiling Rust under QEMU. The repo is public, which these runners need.
- GitHub Pages from a custom workflow: `actions/upload-pages-artifact` in a build job, then `actions/deploy-pages` in a deploy job with `pages: write` and `id-token: write` ([docs.github.com](https://docs.github.com/en/pages/getting-started-with-github-pages/using-custom-workflows-with-github-pages)).
- What each feature rests on, and why PCC needs it:
  - **Settings.** These are the printer's own Web Based Management pages, per Brother's DCP-1610W [Software and Network User's Guide](https://support.brother.com/g/s/id/htmldoc/mfc/cv_dcp1610w/uke/index.html).
  - **Discovery.** It finds printers by mDNS/DNS-SD, per [RFC 6763](https://www.rfc-editor.org/rfc/rfc6763) and Apple's [Bonjour printing spec](https://developer.apple.com/bonjour/printing-specification).
  - **Printing.** It turns files into pages with CUPS `cupsfilter`, per [filter(7)](https://man7.org/linux/man-pages/man7/filter.7.html). Those pages are encoded byte-for-byte like [brlaser](https://github.com/pdewacht/brlaser).
  - **OCR.** It uses Tesseract: see [ImproveQuality](https://tesseract-ocr.github.io/tessdoc/ImproveQuality.html) for why it scans at 300 dpi, and [tessdata](https://github.com/tesseract-ocr/tessdata_best) for the Thai model.
  - **USB in a container.** This needs `--device`, per [podman-run](https://docs.podman.io/en/latest/markdown/podman-run.1.html).
- Pitfall: actions pinned by tag can change under you. Pin each to a full commit SHA.

## 4. Functional Requirements
- FR-1: Pushing tag `vX.Y.Z` shall publish `th33raphat/th3-pcc:X.Y.Z`, `:X.Y` and `:latest`. Each tag is a multi-arch index: one tag name that resolves to the `linux/amd64` or `linux/arm64` image to match the machine that pulls it.
- FR-2: Each platform shall build on a native runner of its own architecture (no QEMU). Before its digest is pushed, it shall pass the smoke test (FR-5).
- FR-3: If either platform fails, no tag shall be written. Per-platform digests already pushed stay untagged and unreferenced.
- FR-4: The release workflow shall refuse a tag whose version differs from `Cargo.toml`, or whose commit isn't on `main`.
- FR-5: Smoke test, run by CI on every PR and push to `main` on both architectures, and by the release before push:
  - the container starts as non-root and `th3-pcc health` exits 0;
  - `th3-pcc --version` prints the crate version;
  - `cupsfilter` turns a Thai+English text file into CUPS raster;
  - `tesseract --list-langs` includes `tha` and `eng`.
- FR-6: The tag push shall create a GitHub release whose notes are that version's section of `CHANGELOG.md`.
- FR-7: A `v*` tag push (or a manual run) shall deploy `site/` to `https://th3r-dev.github.io/printer-control-center/`.
- FR-8: The site shall cover, as use cases, every `##` feature section of the README from "Using it" through "Output files and Save to", plus the CLI and the container. Each use case gives the goal, the steps, the `th3-pcc` command where one exists, and at least one external `https` link to the doc behind it. `scripts/check_site.py` checks this mapping.
- FR-9: The site shall use the app's own design tokens (the `:root` colour, spacing, radius and font variables in `index.html`) and its printer-glyph mark, in light and dark.
- FR-10: The Docker Hub token shall come only from the `DOCKERHUB_TOKEN` secret in the `release` GitHub environment. The Docker Hub username `th33raphat` is fixed in the workflow.

## 5. Non-Functional Requirements
- NFR-1: Workflows pass `actionlint`, and every action is pinned to a full commit SHA.
- NFR-2: Least privilege: `contents: read` by default, with `contents: write`, `pages: write` and `id-token: write` only on the jobs that need them.
- NFR-3: The site is one static HTML file with no build step and no third-party requests, at 1 MB or less.
- NFR-4: Manual review, not a gate. A fresh reviewer shown a blurred screenshot of the site names the product and the first thing to do.
- NFR-5: `cargo clippy --all-targets -D warnings` and `cargo test` stay green.

## 6. Assumptions
- A1: Docker Hub account `th33raphat` (personal) and GitHub org `th3r-dev` are both the user's. The image lives on the first, the code and site on the second. The user adds `DOCKERHUB_TOKEN` to the `release` environment, because a token must never pass through this session.
- A2: Branch flow: `feat/<issue>-…` → PR into `dev` → `dev` merged to `main` → tag `vX.Y.Z` on `main`.
- A3: The site lives in `site/`, not `docs/`, so the SRS files aren't published.
- A4: The README stays the full reference. The site is the task-shaped entry that links into it.
- A5: Rollback means re-running `release.yml` on the previous tag, which re-points `:latest`. A tag protection rule and required reviewers on the `release` environment are the user's call, and are recommended.

## 7. Success Criteria
- Gating (a): the `container` job is green on amd64 and arm64 on the PR, and `cargo test` and `actionlint` pass.
- Repeatable (b), after merge and tag (needs the secret): Docker Hub lists both platforms under `0.2.1`, an anonymous pull on each platform runs `--version` and prints `0.2.1`, and the Pages URL answers 200.
- Site: `check_site.py` passes offline and `--online`, and the NFR-4 review is recorded.
- **Not proven by this:** printing or scanning against a real printer from a Linux host. That needs hardware next to a Linux box and stays an open item in the report.

## 8. Council Review

**Verdict: proceed, with the release made provable before the tag.**

- **Where the council agrees:**
  - The first draft proved that files exist and checks pass, not that the Linux image works.
  - arm64 was built but never started.
  - Nothing could be tested before burning a real tag.
- **Where it clashes:**
  - The Expansionist wanted GHCR, `compose.yaml` and data-driven use cases. All five blind reviewers ranked this the biggest blind spot for 0.2.1, so it's deferred, without ruling it out.
  - First Principles wanted fewer tags. `:X.Y` costs nothing in metadata-action, so it's kept, and the unused `:sha-` tag is dropped.
- **Blind spots the council caught:**
  - Tag/Cargo version drift and tags pushed from outside `main` (FR-4).
  - No rollback path (A5).
  - Cargo.lock needs the version bump too, or the `--locked` build fails.
  - The site could describe unreleased features, so it now deploys on tags (FR-7).
  - Undefined terms, so §1 now defines PCC.
  - The token now sits in a GitHub environment (FR-10).
- **Recommendation:**
  - Split §1 into a gating Linux smoke test and a repeatable release.
  - Smoke-test both architectures in CI and again in the release before push.
  - Add a `workflow_dispatch` dry run.
  - Name the site checker.
  - Make NFR-4 a recorded review.
- **One thing first:** the `container` job in `ci.yml` on both architectures.
