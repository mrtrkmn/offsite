#!/bin/sh
# Upload the signed app and its update feed to the draft release, then publish it.
#
#   app/scripts/publish-release.sh 0.3.0 [--keep-draft]
#
# Run it after app/scripts/release-signed.sh <version>, once the Release
# workflow has created the draft for the tag. It checks that the update feed
# moves forward, uploads Offsite-<version>-macos.zip, appcast.xml and a
# SHA256SUMS.txt covering the app and the command-line program, and publishes
# the release. With --keep-draft it stops before publishing.
#
# Every release goes through this script, even one that only changes the
# command-line program: installed apps follow
# releases/latest/download/appcast.xml, which must never go missing.
set -eu
VERSION="${1:?usage: publish-release.sh <version> [--keep-draft]}"
KEEP_DRAFT=false
case "${2:-}" in
    "") ;;
    --keep-draft) KEEP_DRAFT=true ;;
    *) echo "Unknown option $2. The only option is --keep-draft." >&2; exit 1 ;;
esac
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
DIST="${OFFSITE_DIST:-$REPO/dist}"
FEED_URL="${OFFSITE_FEED_URL:-https://github.com/mrtrkmn/offsite/releases/latest/download/appcast.xml}"
export GH_REPO="${GH_REPO:-mrtrkmn/offsite}"
TAG="v$VERSION"
APP_ZIP="Offsite-$VERSION-macos.zip"
CLI="offsite-$VERSION-macos-universal.tar.gz"
APPCAST="$DIST/appcast.xml"
version_of() { "$REPO/app/scripts/appcast-version.sh" "$1"; }

for file in "$DIST/$APP_ZIP" "$APPCAST"; do
    if [ ! -f "$file" ]; then
        echo "$file is missing. Run app/scripts/release-signed.sh $VERSION first." >&2
        exit 1
    fi
done
if ! grep -q "/download/$TAG/$APP_ZIP\"" "$APPCAST"; then
    echo "$APPCAST is not for $VERSION. Run app/scripts/release-signed.sh $VERSION again." >&2
    exit 1
fi
# A feed left from an earlier, interrupted run would carry the signature and
# length of another zip: Sparkle would refuse that update on every Mac.
if [ "$(sed -n 's/.*length="\([0-9]*\)".*/\1/p' "$APPCAST" | head -1)" != "$(stat -f %z "$DIST/$APP_ZIP")" ]; then
    echo "$APPCAST was written for another build of $APP_ZIP. Run app/scripts/release-signed.sh $VERSION again." >&2
    exit 1
fi
NEW="$(version_of "$APPCAST")"

T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT

# Sparkle offers an update only when its build number is higher.
if curl -fsL "$FEED_URL" -o "$T/published.xml" 2>/dev/null; then
    OLD="$(version_of "$T/published.xml" || true)"
    if [ -n "$OLD" ] && [ "$NEW" -le "$OLD" ]; then
        echo "Build $NEW is not newer than the published build $OLD; Sparkle would not offer it." >&2
        exit 1
    fi
fi

if [ "$(gh release view "$TAG" --json isDraft --jq .isDraft 2>/dev/null || true)" != "true" ]; then
    echo "There is no draft release $TAG. Push the tag $TAG and wait for the Release workflow to create the draft." >&2
    exit 1
fi

gh release download "$TAG" --pattern "$CLI" --dir "$T"
cp "$DIST/$APP_ZIP" "$T/"
(cd "$T" && shasum -a 256 -- "$CLI" "$APP_ZIP" > SHA256SUMS.txt)
gh release upload "$TAG" "$T/$APP_ZIP" "$APPCAST" "$T/SHA256SUMS.txt" --clobber

if [ "$KEEP_DRAFT" = true ]; then
    echo "Uploaded. $TAG stays a draft."
    exit 0
fi
gh release edit "$TAG" --draft=false
case "$VERSION" in
    *-*)
        echo "Published $TAG as a pre-release. The update feed follows full releases only."
        exit 0
        ;;
esac

# GitHub can take a few minutes before "latest" points at the new release
# (about three for 0.3.0), so wait up to five.
i=0
while [ $i -lt 30 ]; do
    if curl -fsL "$FEED_URL" -o "$T/live.xml" 2>/dev/null && [ "$(version_of "$T/live.xml" || true)" = "$NEW" ]; then
        echo "Published $TAG. The update feed offers build $NEW."
        exit 0
    fi
    i=$((i + 1))
    sleep 10
done
echo "Published $TAG, but $FEED_URL does not offer build $NEW yet." >&2
exit 1
