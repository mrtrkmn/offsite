#!/bin/sh
# Checks the pages in site/ (published at https://offsite.mrturkmen.com):
# every page parses, every link inside the site leads to a file, every link
# outside it is https, the three pages Google and the App Store point to
# exist in Turkish (the default, at /) and in English (under /en/), each page
# says its language and links to the same page in the other one, the privacy
# pages say what the apps do with data, and the support pages say what moving
# to the App Store version means for old backups.
#
#   app/scripts/test-site.sh
set -eu
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
exec python3 -I - "$REPO/site" <<'PY'
import os, sys
from html.parser import HTMLParser
from urllib.parse import urlsplit

site = sys.argv[1]
problems = []

class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []
        self.lang = None
    def handle_starttag(self, tag, attrs):
        if tag == "html":
            self.lang = dict(attrs).get("lang")
        for name, value in attrs:
            if name in ("href", "src") and value:
                self.links.append(value)

def target(page, link):
    """The file a link inside the site leads to."""
    path = urlsplit(link).path
    if not path:
        return page
    if path.startswith("/"):
        full = os.path.join(site, path.lstrip("/"))
    else:
        full = os.path.join(os.path.dirname(page), path)
    if path.endswith("/") or os.path.isdir(full):
        full = os.path.join(full, "index.html")
    return os.path.normpath(full)

NEEDED = ("index.html", "privacy/index.html", "support/index.html")
for need in NEEDED + tuple("en/" + page for page in NEEDED):
    if not os.path.isfile(os.path.join(site, need)):
        problems.append(f"missing page: site/{need}")

pages = []
for root, _, files in os.walk(site) if os.path.isdir(site) else []:
    for name in files:
        if name.endswith(".html"):
            pages.append(os.path.join(root, name))

for page in sorted(pages):
    shown = os.path.relpath(page, os.path.dirname(site))
    text = open(page, encoding="utf-8").read()
    parser = Page()
    try:
        parser.feed(text)
        parser.close()
    except Exception as err:
        problems.append(f"{shown} does not parse: {err}")
        continue
    if "TODO" in text:
        problems.append(f"{shown} still says TODO")
    rel = os.path.relpath(page, site)
    english = rel.startswith("en" + os.sep)
    want = "en" if english else "tr"
    if parser.lang != want:
        problems.append(f"{shown} says lang={parser.lang!r}, not {want!r}")
    folder = os.path.dirname(rel[3:] if english else rel)
    here = "/" + (folder + "/" if folder else "")
    other = here if english else "/en" + here
    if other not in parser.links:
        problems.append(f"{shown} does not link to the same page in {'Turkish' if english else 'English'} ({other})")
    for link in parser.links:
        scheme = urlsplit(link).scheme
        if scheme in ("mailto",):
            continue
        if scheme == "http":
            problems.append(f"{shown}: {link} is not https")
        elif scheme == "https":
            continue
        elif scheme:
            problems.append(f"{shown}: {link} has an unexpected scheme")
        elif not os.path.isfile(target(page, link)):
            problems.append(f"{shown}: {link} leads nowhere")

# What the privacy pages must say, and the support pages about moving to the
# App Store version (it cannot see the old backups: drive.file).
SAYS = {
    "en/privacy/index.html": ("drive.file", "keychain", "does not collect", "Limited Use"),
    "privacy/index.html": ("drive.file", "anahtar zinciri", "toplamaz", "Limited Use"),
    "en/support/index.html": ("uploads everything again", "with rclone"),
    "support/index.html": ("baştan yükler", "rclone ile"),
}
for rel, needed in SAYS.items():
    path = os.path.join(site, rel)
    if os.path.isfile(path):
        text = open(path, encoding="utf-8").read()
        for words in needed:
            if words not in text:
                problems.append(f"site/{rel} does not say “{words}”")

for line in problems:
    print("FAIL", line)
print(f"{len(pages)} pages, {len(problems)} problems")
sys.exit(1 if problems else 0)
PY
