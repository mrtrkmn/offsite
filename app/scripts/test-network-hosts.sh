#!/bin/sh
# Every web address in the apps' and the engine's sources is one the privacy
# page accounts for: Google's sign-in and Drive, the Developer ID update feed
# on GitHub, rclone's local sign-in page, and Apple's plist DTD. A new address
# fails here until the privacy page (site/privacy, PRIVACY.md) and this list
# say why it is there.
#
#   app/scripts/test-network-hosts.sh
set -eu
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$REPO"
exec python3 -I - <<'PY'
import os, re, sys

roots = ["crates/offsite/src", "crates/offsite-core/src", "app/Offsite", "app/Kit/Sources"]
# The App Store Info.plist is not on every branch.
files = [f for f in ("app/Offsite-Info.plist", "app/OffsiteAppStore/Info.plist") if os.path.isfile(f)]
for root in roots:
    for top, _, names in os.walk(root):
        for name in names:
            if name.endswith((".rs", ".swift", ".plist", ".xcstrings", ".entitlements")):
                files.append(os.path.join(top, name))

def allowed(host, path, line):
    if host in ("www.googleapis.com", "oauth2.googleapis.com", "accounts.google.com"):
        return True
    if host == "github.com":
        return path == "app/Offsite-Info.plist"  # the Developer ID update feed
    if host == "127.0.0.1":
        return path.startswith("crates/offsite/src/")  # rclone's sign-in page, on this Mac
    if host == "www.apple.com":
        return "DTD" in line  # the plist format, never fetched
    return False

problems = []
for path in sorted(set(files)):
    for number, line in enumerate(open(path, encoding="utf-8", errors="replace"), 1):
        for host in re.findall(r"https?://([A-Za-z0-9.-]+)", line):
            if not allowed(host, path, line):
                problems.append(f"{path}:{number} {host}")

for line in problems:
    print("FAIL", line)
print(f"{len(set(files))} files, {len(problems)} addresses not accounted for")
sys.exit(1 if problems else 0)
PY
