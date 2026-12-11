#!/bin/sh
# Build Offsite.app signed with Developer ID, notarize it and staple the ticket.
#
#   app/scripts/release-signed.sh 0.2.1
#
# Needs, once per Mac:
#   - a "Developer ID Application" certificate for team 27V483ZGBX in the login
#     keychain (Xcode > Settings > Accounts > Manage Certificates > +);
#   - notary credentials saved under the profile name "offsite-notary":
#       xcrun notarytool store-credentials offsite-notary \
#         --key <AuthKey_XXXX.p8> --key-id <KEY ID> --issuer <ISSUER ID>
#
# Output: dist/Offsite-<version>-macos.zip, notarized and stapled.
set -eu
VERSION="${1:?usage: release-signed.sh <version>}"
PROFILE="${NOTARY_PROFILE:-offsite-notary}"
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
BUILD="$REPO/app/build-signed"
DIST="$REPO/dist"
APP="$BUILD/Build/Products/Release/Offsite.app"
ZIP="$DIST/Offsite-$VERSION-macos.zip"

if ! security find-identity -v -p codesigning | grep -q '"Developer ID Application: .*(27V483ZGBX)"'; then
    echo "No Developer ID Application certificate for team 27V483ZGBX in the keychain." >&2
    exit 1
fi

rm -rf "$BUILD"
mkdir -p "$DIST"
xcodebuild -project "$REPO/app/Offsite.xcodeproj" -scheme Offsite -configuration Release \
    -derivedDataPath "$BUILD" -destination "generic/platform=macOS" \
    MARKETING_VERSION="$VERSION" CURRENT_PROJECT_VERSION="$(date +%Y%m%d%H%M)" \
    build | tail -5

codesign --verify --deep --strict --verbose=2 "$APP"
codesign -dv --verbose=2 "$APP/Contents/Helpers/offsite" 2>&1 | grep -E 'Authority=Developer ID|flags=.*runtime|Timestamp'
echo "app: $(lipo -archs "$APP/Contents/MacOS/Offsite")  engine: $(lipo -archs "$APP/Contents/Helpers/offsite")"
if codesign -d --entitlements - "$APP" 2>/dev/null | grep -q get-task-allow; then
    echo "The app still asks for get-task-allow; notarization would fail." >&2
    exit 1
fi

rm -f "$ZIP"
ditto -c -k --keepParent "$APP" "$ZIP"
OUT="$(xcrun notarytool submit "$ZIP" --keychain-profile "$PROFILE" --wait)"
echo "$OUT"
if ! echo "$OUT" | grep -q "status: Accepted"; then
    ID="$(echo "$OUT" | sed -n "s/^ *id: //p" | head -1)"
    xcrun notarytool log "$ID" --keychain-profile "$PROFILE" >&2
    exit 1
fi
xcrun stapler staple "$APP"
xcrun stapler validate "$APP"
rm -f "$ZIP"
ditto -c -k --keepParent "$APP" "$ZIP"
spctl --assess --type execute --verbose=2 "$APP"
shasum -a 256 "$ZIP"
