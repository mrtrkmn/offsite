#!/bin/sh
# Build the App Store version, export it as a signed installer package, check
# what is inside the package, and upload it to App Store Connect.
#
#   ASC_KEY_ID=<key id> ASC_ISSUER_ID=<issuer id> app/scripts/release-appstore.sh 0.4.0 [--upload]
#   app/scripts/release-appstore.sh --check <Offsite.app or .pkg> <version>
#
# Needs, once per Mac: an App Store Connect API key with the Admin role, saved
# as ~/.appstoreconnect/private_keys/AuthKey_<key id>.p8. Xcode gets the key's
# path and altool its id; this script never reads it. With it, Xcode signs
# with Apple's cloud-managed distribution certificates and makes the
# provisioning profile itself (automatic signing). An App Manager key cannot
# use those certificates: the export then fails with "Cloud signing
# permission error".
#
# The version is three numbers (1.2.3) and every change must be committed, so
# that a build always matches one commit. After an upload the script tags that
# commit appstore-<version>-<build> (locally; push the tag yourself).
#
# Output: dist/appstore/Offsite-<version>.pkg. Without --upload nothing leaves
# this Mac.
set -eu
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
TEAM=27V483ZGBX
BUNDLE=io.github.mrtrkmn.offsite.appstore

fail() { echo "$*" >&2; exit 1; }
ok() { echo "ok   $*"; }

# The entitlement keys a signed file asks for, sorted, one line.
keys() {
    codesign -d --entitlements - --xml "$1" 2>/dev/null | python3 -I -c '
import plistlib, sys
data = sys.stdin.buffer.read()
print(" ".join(sorted(plistlib.loads(data)) if data.strip() else []))'
}
# The first signing authority of a signed file.
authority() {
    codesign -dvv "$1" 2>&1 | sed -n 's/^Authority=//p' | head -1
}

check() { # <Offsite.app or .pkg> <version>
    target="$1"; version="$2"
    case "$target" in
    *.pkg)
        [ -f "$target" ] || fail "$target is missing."
        expanded="$(mktemp -d)"
        pkgutil --expand-full "$target" "$expanded/pkg" >/dev/null
        app="$(find "$expanded/pkg" -maxdepth 5 -type d -name Offsite.app | head -1)"
        [ -n "$app" ] || fail "$target has no Offsite.app inside."
        ;;
    *) app="$target"; [ -d "$app" ] || fail "$app is missing." ;;
    esac
    plist="$app/Contents/Info.plist"
    engine="$app/Contents/Helpers/offsite"
    read_plist() { /usr/libexec/PlistBuddy -c "Print :$1" "$plist" 2>/dev/null || true; }

    [ "$(read_plist CFBundleIdentifier)" = "$BUNDLE" ] || fail "Offsite.app is $(read_plist CFBundleIdentifier), not $BUNDLE."
    shown="$(read_plist CFBundleShortVersionString)"
    [ "$shown" = "$version" ] || fail "Offsite.app is $shown, not $version."
    ok "bundle $BUNDLE $version (build $(read_plist CFBundleVersion))"

    echo "$(read_plist OffsiteGoogleClientID)" | grep -Eq '^[0-9]+-[a-z0-9]+\.apps\.googleusercontent\.com$' \
        || fail "Offsite.app has no Google client ID (OFFSITE_GOOGLE_CLIENT_ID): nobody could sign in to Google Drive."
    ok "Google client ID"

    ! find "$app/Contents" -maxdepth 3 -iname '*sparkle*' | grep -q . \
        || fail "Offsite.app contains Sparkle, which the App Store does not allow."
    [ -f "$app/Contents/embedded.provisionprofile" ] || fail "Offsite.app has no embedded.provisionprofile."
    [ -f "$app/Contents/Resources/PrivacyInfo.xcprivacy" ] || fail "Offsite.app has no PrivacyInfo.xcprivacy."
    ok "no Sparkle, provisioning profile and privacy manifest present"

    app_keys="$(keys "$app")"
    for key in com.apple.security.app-sandbox com.apple.security.network.client \
               com.apple.security.files.user-selected.read-write com.apple.security.files.bookmarks.app-scope; do
        case " $app_keys " in *" $key "*) ;; *) fail "Offsite.app does not ask for $key." ;; esac
    done
    case " $app_keys " in *get-task-allow*) fail "Offsite.app asks for get-task-allow: a debug build." ;; esac
    ok "app entitlements"

    [ -f "$engine" ] || fail "Offsite.app has no engine at Contents/Helpers/offsite."
    engine_keys="$(keys "$engine")"
    [ "$engine_keys" = "com.apple.security.app-sandbox com.apple.security.inherit" ] \
        || fail "The engine entitlements are '$engine_keys', not app-sandbox and inherit only: it would not run inside the app's sandbox."
    identifier="$(codesign -dv "$engine" 2>&1 | sed -n 's/^Identifier=//p')"
    [ "$identifier" = "$BUNDLE.engine" ] || fail "The engine is signed as $identifier, not $BUNDLE.engine."
    archs="$(lipo -archs "$engine")"
    case " $archs " in *" arm64 "*) ;; *) fail "The engine has $archs, not x86_64 arm64." ;; esac
    case " $archs " in *" x86_64 "*) ;; *) fail "The engine has $archs, not x86_64 arm64." ;; esac
    ok "engine entitlements, identifier and architectures ($archs)"

    # Who signed it last: everything above can be checked on any build.
    for code in "$app" "$engine"; do
        who="$(authority "$code")"
        case "$who" in
        "Apple Distribution: "*"($TEAM)") ;;
        *) fail "$(basename "$code") is not signed with Apple Distribution ($TEAM) but '${who:-no certificate}'." ;;
        esac
    done
    codesign --verify --deep --strict "$app" || fail "Offsite.app's signature does not verify."
    ok "signed with Apple Distribution ($TEAM)"
    case "$target" in
    *.pkg)
        pkgutil --check-signature "$target" \
            | grep -Eq "^ *1\. (3rd Party Mac Developer Installer|Mac Installer Distribution|Apple Mac Installer Distribution): .*\($TEAM\)" \
            || fail "$target is not signed with a Mac installer certificate."
        ok "package signed for the Mac App Store"
        rm -rf "$expanded"
        ;;
    esac
}

if [ "${1:-}" = --check ]; then
    [ $# -eq 3 ] || fail "usage: release-appstore.sh --check <Offsite.app or .pkg> <version>"
    check "$2" "$3"
    exit 0
fi

VERSION="${1:?usage: release-appstore.sh <version> [--upload]}"
UPLOAD=no
case "${2:-}" in
"") ;;
--upload) UPLOAD=yes ;;
*) fail "Unknown option $2" ;;
esac
echo "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || fail "$VERSION is not a version like 1.2.3."
[ -n "${ASC_KEY_ID:-}" ] && [ -n "${ASC_ISSUER_ID:-}" ] \
    || fail "Set ASC_KEY_ID and ASC_ISSUER_ID to the App Store Connect API key's id and issuer id."
git -C "$REPO" rev-parse -q --verify HEAD >/dev/null || fail "$REPO has no commit to build from."
changes="$(git -C "$REPO" status --porcelain)"
[ -z "$changes" ] || fail "These changes are not committed, so the build would match no commit:
$changes"
COMMIT="$(git -C "$REPO" rev-parse HEAD)"
BUILD_NUMBER="$(date +%Y%m%d%H%M)"
KEY="$HOME/.appstoreconnect/private_keys/AuthKey_$ASC_KEY_ID.p8"
[ -f "$KEY" ] || fail "No App Store Connect API key at $KEY."

BUILD="$REPO/app/build-appstore-release"
DIST="$REPO/dist/appstore"
PKG="$DIST/Offsite-$VERSION.pkg"
rm -rf "$BUILD"
mkdir -p "$BUILD" "$DIST"
rm -f "$PKG"
set -- -allowProvisioningUpdates -authenticationKeyPath "$KEY" \
    -authenticationKeyID "$ASC_KEY_ID" -authenticationKeyIssuerID "$ASC_ISSUER_ID"

echo "Archiving $VERSION ($BUILD_NUMBER) from $COMMIT…"
xcodebuild archive -project "$REPO/app/Offsite.xcodeproj" -scheme "Offsite (App Store)" -configuration Release \
    -destination "generic/platform=macOS" -archivePath "$BUILD/Offsite.xcarchive" -derivedDataPath "$BUILD/data" \
    MARKETING_VERSION="$VERSION" CURRENT_PROJECT_VERSION="$BUILD_NUMBER" "$@" \
    > "$BUILD/archive.log" 2>&1 || { tail -30 "$BUILD/archive.log"; fail "The archive failed; the whole log is $BUILD/archive.log."; }

echo "Exporting the installer package…"
xcodebuild -exportArchive -archivePath "$BUILD/Offsite.xcarchive" \
    -exportOptionsPlist "$REPO/app/OffsiteAppStore/ExportOptions.plist" -exportPath "$BUILD/export" "$@" \
    > "$BUILD/export.log" 2>&1 || { tail -30 "$BUILD/export.log"; fail "The export failed; the whole log is $BUILD/export.log."; }
exported="$(find "$BUILD/export" -maxdepth 1 -name '*.pkg' | head -1)"
[ -n "$exported" ] || fail "The export made no .pkg; see $BUILD/export.log."
mv "$exported" "$PKG"

check "$PKG" "$VERSION"
echo "$PKG"
if [ "$UPLOAD" = yes ]; then
    xcrun altool --upload-app --type macos --file "$PKG" --apiKey "$ASC_KEY_ID" --apiIssuer "$ASC_ISSUER_ID"
    TAG="appstore-$VERSION-$BUILD_NUMBER"
    git -C "$REPO" tag -a "$TAG" -m "App Store $VERSION ($BUILD_NUMBER)" "$COMMIT"
    echo "Uploaded $VERSION ($BUILD_NUMBER) from $COMMIT, tagged $TAG. Push it: git push origin $TAG"
fi
