#!/bin/sh
# Checks the pages in site/ (published at https://offsite.mrturkmen.com):
# every page parses, every link inside the site leads to a file, every link
# outside it is https, the three pages Google and the App Store point to
# exist, the privacy page says what the apps do with data, and the support
# page says what moving to the App Store version means for old backups.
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
    def handle_starttag(self, tag, attrs):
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

for need in ("index.html", "privacy/index.html", "support/index.html"):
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

privacy = os.path.join(site, "privacy", "index.html")
if os.path.isfile(privacy):
    text = open(privacy, encoding="utf-8").read()
    for words in ("drive.file", "keychain", "does not collect"):
        if words not in text:
            problems.append(f"site/privacy/index.html does not say “{words}”")

support = os.path.join(site, "support", "index.html")
if os.path.isfile(support):
    text = open(support, encoding="utf-8").read()
    # Moving to the App Store version: it cannot see the old backups (drive.file).
    for words in ("uploads everything again", "with rclone"):
        if words not in text:
            problems.append(f"site/support/index.html does not say “{words}”")

for line in problems:
    print("FAIL", line)
print(f"{len(pages)} pages, {len(problems)} problems")
sys.exit(1 if problems else 0)
PY
