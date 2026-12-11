#!/bin/sh
# Print the build number (sparkle:version) of the update in a Sparkle appcast.
#
#   app/scripts/appcast-version.sh dist/appcast.xml
#
# Sparkle writes it either as an element or as an attribute of the enclosure;
# both are read. Exits 1 when the file has none.
set -eu
FILE="${1:?usage: appcast-version.sh <appcast.xml>}"
[ -f "$FILE" ] || exit 1
VERSION="$(sed -n \
    -e 's/.*<sparkle:version>\([^<]*\)<\/sparkle:version>.*/\1/p' \
    -e 's/.*sparkle:version="\([^"]*\)".*/\1/p' "$FILE" | head -1)"
[ -n "$VERSION" ] || exit 1
echo "$VERSION"
