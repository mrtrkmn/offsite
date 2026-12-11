#!/bin/sh
# Every text the app can show has a Turkish translation in
# app/Offsite/Localizable.xcstrings, with the same placeholders, and the
# Turkish keeps the house rules (no long dash, no semicolon).
#
#   app/scripts/test-localization.sh
#
# The list of texts comes from the compiler: Xcode extracts the app's while it
# builds, and the same compiler flag is used for OffsiteKit, whose texts are
# looked up in the app's catalog (String(localized:) uses Bundle.main).
set -eu
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="$(mktemp -d)"
trap 'rm -rf "$OUT"' EXIT

# Both targets: some texts exist only in the App Store build.
for scheme in Offsite "Offsite (App Store)"; do
    xcodebuild -project "$REPO/app/Offsite.xcodeproj" -scheme "$scheme" -configuration Debug \
        -derivedDataPath "$REPO/app/build" build -quiet 2>/dev/null
done
(cd "$REPO/app/Kit" && swift build --scratch-path "$OUT/kit-build" \
    -Xswiftc -emit-localized-strings -Xswiftc -emit-localized-strings-path -Xswiftc "$OUT/kit" >/dev/null 2>&1)

python3 -I - "$REPO/app/Offsite/Localizable.xcstrings" "$OUT/kit" \
    "$REPO/app/build/Build/Intermediates.noindex/Offsite.build/Debug" <<'PY'
import json, os, re, sys

catalog_path, *dirs = sys.argv[1:]
keys = set()
for top in dirs:
    for root, _, files in os.walk(top):
        for name in files:
            if name.endswith(".stringsdata"):
                data = json.load(open(os.path.join(root, name)))
                for entry in data.get("tables", {}).get("Localizable", []):
                    keys.add(entry["key"])

if not os.path.exists(catalog_path):
    print(f"FAIL {catalog_path} does not exist ({len(keys)} texts need Turkish)")
    sys.exit(1)
strings = json.load(open(catalog_path))["strings"]
spec = re.compile(r"%(?:\d+\$)?(lld|ld|d|@|lf|f)")
problems = []
for key in sorted(keys):
    entry = strings.get(key)
    if entry is None:
        problems.append(f"missing: {key!r}")
        continue
    if entry.get("shouldTranslate") is False:
        continue
    unit = entry.get("localizations", {}).get("tr", {}).get("stringUnit", {})
    value = unit.get("value", "")
    if unit.get("state") != "translated" or not value:
        problems.append(f"not translated: {key!r}")
        continue
    if sorted(spec.findall(key)) != sorted(spec.findall(value)):
        problems.append(f"placeholders differ: {key!r} -> {value!r}")
    if "—" in value or ";" in value:
        problems.append(f"long dash or semicolon: {value!r}")
for key in sorted(set(strings) - keys):
    problems.append(f"no longer used: {key!r}")

for line in problems:
    print("FAIL", line)
print(f"{len(keys)} texts, {len(problems)} problems")
sys.exit(1 if problems else 0)
PY
