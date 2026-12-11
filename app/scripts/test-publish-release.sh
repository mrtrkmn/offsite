#!/bin/sh
# Tests for the checks app/scripts/publish-release.sh makes before it uploads
# anything. Run from the repository root. Reads GitHub (gh release view), never
# writes to it.
set -u
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
fail=0
expect() { # <name> <text the error must contain> <command...>
    name="$1"; want="$2"; shift 2
    out="$("$@" 2>&1)"; code=$?
    if [ $code -ne 0 ] && printf '%s' "$out" | grep -qF "$want"; then echo "ok   $name"
    else echo "FAIL $name: exit $code, output: $out"; fail=1; fi
}
feed() { # <file> <build> <version> [length]
    printf '<rss><channel><item><sparkle:version>%s</sparkle:version><enclosure url="https://github.com/mrtrkmn/offsite/releases/download/v%s/Offsite-%s-macos.zip" length="%s" sparkle:edSignature="x"/></item></channel></rss>\n' "$2" "$3" "$3" "${4:-4}" > "$1"
}
mkdir -p "$T/empty" "$T/dist"
echo zip > "$T/dist/Offsite-0.0.1-macos.zip"
feed "$T/dist/appcast.xml" 202612111252 0.0.1
feed "$T/newer.xml" 999999999999 0.9.9
feed "$T/older.xml" 1 0.0.0

expect "stops when the signed app is missing" "is missing" \
    env OFFSITE_DIST="$T/empty" app/scripts/publish-release.sh 0.0.1 --keep-draft
expect "stops when appcast.xml is for another version" "is not for 0.0.2" \
    env OFFSITE_DIST="$T/dist" sh -c 'cp "$OFFSITE_DIST/Offsite-0.0.1-macos.zip" "$OFFSITE_DIST/Offsite-0.0.2-macos.zip"; app/scripts/publish-release.sh 0.0.2 --keep-draft'
expect "stops on an unknown option" "Unknown option --keep-drat" \
    env OFFSITE_DIST="$T/dist" app/scripts/publish-release.sh 0.0.1 --keep-drat
mkdir -p "$T/stale"
echo zip > "$T/stale/Offsite-0.0.1-macos.zip"
feed "$T/stale/appcast.xml" 202612111252 0.0.1 999
expect "stops when appcast.xml was written for another build of the zip" "was written for another build" \
    env OFFSITE_DIST="$T/stale" app/scripts/publish-release.sh 0.0.1 --keep-draft
expect "stops when the build is not newer than the published one" "is not newer than the published build 999999999999" \
    env OFFSITE_DIST="$T/dist" OFFSITE_FEED_URL="file://$T/newer.xml" app/scripts/publish-release.sh 0.0.1 --keep-draft
expect "stops when there is no draft release" "Push the tag v0.0.1" \
    env OFFSITE_DIST="$T/dist" OFFSITE_FEED_URL="file://$T/older.xml" app/scripts/publish-release.sh 0.0.1 --keep-draft
exit $fail
