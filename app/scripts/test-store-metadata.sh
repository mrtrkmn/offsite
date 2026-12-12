#!/bin/sh
# Checks the App Store text and screenshots in app/AppStore before they are
# entered in App Store Connect, for each language (tr is the primary one,
# en-US the second): Apple's length limits, the three addresses lead to pages
# in site/, the text promises nothing the App Store version lacks, and every
# screenshot is a 2880x1800 picture without transparency.
#
#   app/scripts/test-store-metadata.sh
set -eu
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
exec python3 -I - "$REPO" <<'PY'
import os, re, subprocess, sys

repo = sys.argv[1]
problems = []
LOCALES = ("tr", "en-US")

def check(locale):
    meta = os.path.join(repo, "app/AppStore/metadata", locale)
    shots = os.path.join(repo, "app/AppStore/screenshots", locale)
    limits = {  # file: (largest size, measured in)
        "name": (30, "characters"), "subtitle": (30, "characters"), "keywords": (100, "bytes"),
        "promotional_text": (170, "characters"), "description": (4000, "characters"),
        "release_notes": (4000, "characters"),
    }
    urls = ("support_url", "privacy_url", "marketing_url")
    text = {}
    for name in list(limits) + list(urls):
        path = os.path.join(meta, name + ".txt")
        if not os.path.isfile(path):
            problems.append(f"missing: app/AppStore/metadata/{locale}/{name}.txt")
            continue
        text[name] = open(path, encoding="utf-8").read().strip()
        if not text[name]:
            problems.append(f"empty: {locale}/{name}.txt")
    for name, (most, unit) in limits.items():
        if name in text:
            size = len(text[name].encode()) if unit == "bytes" else len(text[name])
            if size > most:
                problems.append(f"{locale}/{name}.txt is {size} {unit}, more than {most}")

    for name in urls:
        url = text.get(name, "")
        if not url.startswith("https://offsite.mrturkmen.com/"):
            problems.append(f"{name}.txt is {url!r}, not an https://offsite.mrturkmen.com/ address")
            continue
        page = url[len("https://offsite.mrturkmen.com/"):]
        target = os.path.join(repo, "site", page, "index.html") if page.endswith("/") or not page else os.path.join(repo, "site", page)
        if not os.path.isfile(target):
            problems.append(f"{name}.txt leads to {url}, which site/ does not have")
        # The site is Turkish at / and English under /en/.
        if (locale == "en-US") != page.startswith("en/"):
            problems.append(f"{locale}/{name}.txt leads to {url}, a page in the other language")

    forbidden = ("iphone", "whatsapp", "rclone", "command line", "command-line", "terminal", "developer id",
                 "komut satırı", "terminal")
    for name, value in text.items():
        for word in forbidden:
            if word in value.lower():
                problems.append(f"{name}.txt mentions “{word}”, which the App Store version does not have")
    for word in ("google", "apple"):
        if word in text.get("keywords", "").lower():
            problems.append(f"keywords.txt contains the trademark “{word}”")

    pictures = sorted(f for f in os.listdir(shots) if f.endswith(".png")) if os.path.isdir(shots) else []
    if not 1 <= len(pictures) <= 10:
        problems.append(f"{locale}: {len(pictures)} screenshots; the App Store takes 1 to 10")
    for picture in pictures:
        out = subprocess.run(["sips", "-g", "pixelWidth", "-g", "pixelHeight", "-g", "hasAlpha",
                              os.path.join(shots, picture)], capture_output=True, text=True).stdout
        found = dict(re.findall(r"^\s+(\w+): (\S+)$", out, re.M))
        if (found.get("pixelWidth"), found.get("pixelHeight")) != ("2880", "1800"):
            problems.append(f"{locale}/{picture} is {found.get('pixelWidth')}x{found.get('pixelHeight')}, not 2880x1800")
        if found.get("hasAlpha") != "no":
            problems.append(f"{locale}/{picture} has transparency")

    return len(text), len(pictures)

notes = os.path.join(repo, "app/AppStore/review_notes.txt")
if not os.path.isfile(notes) or not open(notes, encoding="utf-8").read().strip():
    problems.append("missing or empty: app/AppStore/review_notes.txt")

counts = {locale: check(locale) for locale in LOCALES}

for line in problems:
    print("FAIL", line)
print(", ".join(f"{locale}: {t} texts, {p} screenshots" for locale, (t, p) in counts.items()) + f", {len(problems)} problems")
sys.exit(1 if problems else 0)
PY
