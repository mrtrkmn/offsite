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
#   - the Sparkle signing key in the login keychain (generate_keys, once; keep
#     a copy of it in a password manager: without it no update can be signed).
#
# Output: dist/Offsite-<version>-macos.zip, notarized and stapled, and
# dist/appcast.xml, the update feed for it. app/scripts/publish-release.sh
# uploads both.
set -eu
VERSION="${1:?usage: release-signed.sh <version>}"
PROFILE="${NOTARY_PROFILE:-offsite-notary}"
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
BUILD="$REPO/app/build-signed"
DIST="$REPO/dist"
APP="$BUILD/Build/Products/Release/Offsite.app"
ZIP="$DIST/Offsite-$VERSION-macos.zip"
DOWNLOADS="https://github.com/mrtrkmn/offsite/releases/download/v$VERSION"

ID="$(security find-identity -v -p codesigning | sed -n 's/.*) \([0-9A-F]\{40\}\) "Developer ID Application: .*(27V483ZGBX)"/\1/p' | head -1)"
if [ -z "$ID" ]; then
    echo "No Developer ID Application certificate for team 27V483ZGBX in the keychain." >&2
    exit 1
fi

rm -rf "$BUILD"
mkdir -p "$DIST"
# Nothing from an earlier run may be left next to the new files: a feed for
# another zip would be published with it.
rm -f "$ZIP" "$DIST/appcast.xml"
xcodebuild -project "$REPO/app/Offsite.xcodeproj" -scheme Offsite -configuration Release \
    -derivedDataPath "$BUILD" -destination "generic/platform=macOS" \
    MARKETING_VERSION="$VERSION" CURRENT_PROJECT_VERSION="$(date +%Y%m%d%H%M)" \
    build | tail -5

SPARKLE_BIN="$(find "$BUILD/SourcePackages/artifacts" -path '*/Sparkle/bin/generate_appcast' 2>/dev/null | head -1)"
if [ -z "$SPARKLE_BIN" ]; then
    echo "Sparkle's tools are not in $BUILD/SourcePackages/artifacts." >&2
    exit 1
fi
SPARKLE_BIN="$(dirname "$SPARKLE_BIN")"

# Xcode signs Sparkle.framework but not the programs inside it; notarization
# wants every one of them signed with Developer ID, the hardened runtime and a
# timestamp. Order and flags follow Sparkle's documentation. The app is signed
# again last, because its seal covers the framework.
F="$APP/Contents/Frameworks/Sparkle.framework"
for code in "$F/Versions/B/XPCServices/Installer.xpc" "$F/Versions/B/XPCServices/Downloader.xpc" \
            "$F/Versions/B/Autoupdate" "$F/Versions/B/Updater.app" "$F"; do
    codesign --force --options runtime --timestamp --sign "$ID" --preserve-metadata=entitlements "$code"
done
codesign --force --options runtime --timestamp --sign "$ID" --preserve-metadata=entitlements,requirements,flags "$APP"

if [ "$(/usr/libexec/PlistBuddy -c 'Print :SUPublicEDKey' "$APP/Contents/Info.plist")" != "$("$SPARKLE_BIN/generate_keys" -p)" ]; then
    echo "The app's SUPublicEDKey does not match the Sparkle key in the keychain." >&2
    exit 1
fi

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
    SUBMISSION="$(echo "$OUT" | sed -n "s/^ *id: //p" | head -1)"
    xcrun notarytool log "$SUBMISSION" --keychain-profile "$PROFILE" >&2
    exit 1
fi
xcrun stapler staple "$APP"
xcrun stapler validate "$APP"
rm -f "$ZIP"
ditto -c -k --keepParent "$APP" "$ZIP"
spctl --assess --type execute --verbose=2 "$APP"
shasum -a 256 "$ZIP"

# The update feed: one item, the zip above, signed with the Sparkle key.
STAGE="$DIST/appcast-staging"
rm -rf "$STAGE" "$DIST/appcast.xml"
mkdir -p "$STAGE"
cp "$ZIP" "$STAGE/"
"$SPARKLE_BIN/generate_appcast" --download-url-prefix "$DOWNLOADS/" \
    --link "https://github.com/mrtrkmn/offsite/releases/tag/v$VERSION" "$STAGE"
mv "$STAGE/appcast.xml" "$DIST/appcast.xml"
rm -rf "$STAGE"

BUILT="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$APP/Contents/Info.plist")"
FEED="$("$REPO/app/scripts/appcast-version.sh" "$DIST/appcast.xml" || true)"
if [ "$FEED" != "$BUILT" ]; then
    echo "appcast.xml offers build '$FEED', the app is build $BUILT." >&2
    exit 1
fi
if ! grep -q 'sparkle:edSignature=' "$DIST/appcast.xml"; then
    echo "appcast.xml has no Sparkle signature." >&2
    exit 1
fi
if ! grep -q "url=\"$DOWNLOADS/Offsite-$VERSION-macos.zip\"" "$DIST/appcast.xml"; then
    echo "appcast.xml does not point at $DOWNLOADS/Offsite-$VERSION-macos.zip." >&2
    exit 1
fi
echo "feed: build $FEED, signed, $DOWNLOADS/Offsite-$VERSION-macos.zip"
