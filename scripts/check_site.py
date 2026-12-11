#!/usr/bin/env python3
"""Check that site/index.html covers every README feature section.

Usage: check_site.py [--online] [--selftest]

Each README `##` section from "Using it" through "Output files and Save to",
plus "From the terminal" and "Run in a container", needs at least one
use case (`<article class="uc" data-readme="...">`). Each use case needs a
link to its README section and at least one external https source.
--online also fetches every external link and fails on an HTTP error.
"""

import re
import sys
import urllib.request
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "https://github.com/th3r-dev/printer-control-center"
FIRST, LAST = "Using it", "Output files and Save to"
EXTRA = ["From the terminal", "Run in a container"]
MAX_BYTES = 1_000_000


def slug(heading):
    return re.sub(r"[^\w\- ]", "", heading.lower()).replace(" ", "-")


def required_sections(readme):
    heads = re.findall(r"^## (.+?)\s*$", readme, re.M)
    if FIRST not in heads or LAST not in heads:
        raise ValueError(f"README lost the '{FIRST}' or '{LAST}' heading")
    return heads, heads[heads.index(FIRST) : heads.index(LAST) + 1] + EXTRA


class Cases(HTMLParser):
    def __init__(self):
        super().__init__()
        self.cases, self.current, self.remote = [], None, []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "article" and "uc" in (a.get("class") or "").split():
            self.current = {"id": a.get("id"), "readme": a.get("data-readme"), "links": []}
            self.cases.append(self.current)
        if tag == "a" and self.current is not None and a.get("href"):
            self.current["links"].append(a["href"])
        for key in ("src",):
            if (a.get(key) or "").startswith(("http:", "https:", "//")):
                self.remote.append(a[key])
        if tag == "link" and a.get("rel") == "stylesheet":
            self.remote.append(a.get("href"))

    def handle_endtag(self, tag):
        if tag == "article":
            self.current = None


def problems(readme, html):
    found = []
    heads, required = required_sections(readme)
    parser = Cases()
    parser.feed(html)
    if len(html.encode()) > MAX_BYTES:
        found.append(f"site is over {MAX_BYTES} bytes")
    found += [f"loads a remote resource: {r}" for r in parser.remote]
    covered = {c["readme"] for c in parser.cases}
    found += [f"no use case for README section '{h}'" for h in required if h not in covered]
    for c in parser.cases:
        name = c["id"] or "?"
        if c["readme"] not in heads:
            found.append(f"{name}: data-readme '{c['readme']}' is not a README section")
            continue
        if f"{REPO}#{slug(c['readme'])}" not in c["links"]:
            found.append(f"{name}: no link to {REPO}#{slug(c['readme'])}")
        if not [u for u in c["links"] if u.startswith("https://") and not u.startswith(REPO)]:
            found.append(f"{name}: no external https source")
    return found, parser.cases


def fetch_errors(cases):
    errors = []
    urls = sorted({u for c in cases for u in c["links"] if u.startswith("https://") and "#" not in u})
    for url in urls:
        req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0 (link check)"})
        try:
            with urllib.request.urlopen(req, timeout=20) as r:
                print(f"  {r.status} {url}")
        except Exception as e:
            errors.append(f"{url}: {e}")
    return errors


def selftest():
    readme = "## Install\n## Using it\n## Supplies\n## Output files and Save to\n## From the terminal\n## Run in a container\n"
    good = "".join(
        f'<article class="uc" id="c{i}" data-readme="{h}"><a href="{REPO}#{slug(h)}"></a><a href="https://example.org/"></a></article>'
        for i, h in enumerate(["Using it", "Supplies", "Output files and Save to", "From the terminal", "Run in a container"])
    )
    assert problems(readme, good)[0] == [], problems(readme, good)[0]
    missing = good.replace('data-readme="Supplies"', 'data-readme="Install"')
    assert "no use case for README section 'Supplies'" in problems(readme, missing)[0]
    no_src = good.replace('<a href="https://example.org/"></a>', "", 1)
    assert "c0: no external https source" in problems(readme, no_src)[0]
    remote = good + '<script src="https://cdn.example/x.js"></script>'
    assert any("remote resource" in p for p in problems(readme, remote)[0])
    assert slug("Every printer setting, without the printer's buttons") == "every-printer-setting-without-the-printers-buttons"
    assert slug("Scan and print (copy)") == "scan-and-print-copy"
    print("selftest ok")


def main(argv):
    if "--selftest" in argv:
        selftest()
        return 0
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    html = (ROOT / "site" / "index.html").read_text(encoding="utf-8")
    found, cases = problems(readme, html)
    if "--online" in argv:
        found += fetch_errors(cases)
    for p in found:
        print(f"check_site: {p}", file=sys.stderr)
    if not found:
        print(f"check_site: ok, {len(cases)} use cases cover every README feature section")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
