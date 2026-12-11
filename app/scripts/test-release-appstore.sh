#!/bin/sh
# Tests for the checks app/scripts/release-appstore.sh makes before it
# uploads: each case builds a small Offsite.app that is right in every way but
# one and expects the check to name that one. Nothing is built with Xcode and
# nothing is uploaded. Run from the repository root.
set -u
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
fail=0
expect() { # <name> <text the error must contain> <command...>
    # Only the error output counts: the "ok" lines name the checks that passed.
    name="$1"; want="$2"; shift 2
    out="$("$@" 2>&1 >/dev/null)"; code=$?
    if [ $code -ne 0 ] && printf '%s' "$out" | grep -qF "$want"; then echo "ok   $name"
    else echo "FAIL $name: exit $code, output: $out"; fail=1; fi
}
SCRIPT="$PWD/app/scripts/release-appstore.sh"
echo 'int main(void) { return 0; }' > "$T/main.c"
clang -arch arm64 -arch x86_64 -o "$T/universal" "$T/main.c"
clang -arch arm64 -o "$T/thin" "$T/main.c"
ents() { # <file> <key>...: an entitlements file with these keys set to true
    file="$1"; shift
    { echo '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>'
      for key in "$@"; do echo "<key>$key</key><true/>"; done
      echo '</dict></plist>'; } > "$file"
}
S=com.apple.security
ents "$T/app.ents" $S.app-sandbox $S.network.client $S.files.user-selected.read-write $S.files.bookmarks.app-scope
ents "$T/debug.ents" $S.app-sandbox $S.network.client $S.files.user-selected.read-write $S.files.bookmarks.app-scope com.apple.security.get-task-allow
ents "$T/engine.ents" $S.app-sandbox $S.inherit
ents "$T/lonely.ents" $S.app-sandbox
sign_engine() { # <app> <entitlements>
    codesign --force --sign - --identifier io.github.mrtrkmn.offsite.appstore.engine --entitlements "$2" "$1/Contents/Helpers/offsite" 2>/dev/null
}
sign_app() { # <app> <entitlements>
    codesign --force --sign - --entitlements "$2" "$1" 2>/dev/null
}
make_app() { # <case>: an Offsite.app that is right in every way but its signature
    A="$T/$1/Offsite.app"
    mkdir -p "$A/Contents/MacOS" "$A/Contents/Helpers" "$A/Contents/Resources" "$A/Contents/Frameworks"
    cp "$T/universal" "$A/Contents/MacOS/Offsite"
    cp "$T/universal" "$A/Contents/Helpers/offsite"
    cat > "$A/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>Offsite</string>
<key>CFBundleIdentifier</key><string>io.github.mrtrkmn.offsite.appstore</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.0.1</string>
<key>CFBundleVersion</key><string>202612110000</string>
<key>OffsiteGoogleClientID</key><string>123-abc.apps.googleusercontent.com</string>
</dict></plist>
PLIST
    echo profile > "$A/Contents/embedded.provisionprofile"
    echo manifest > "$A/Contents/Resources/PrivacyInfo.xcprivacy"
    sign_engine "$A" "$T/engine.ents"
    sign_app "$A" "$T/app.ents"
    echo "$A"
}

A="$(make_app no-client)"
/usr/libexec/PlistBuddy -c 'Set :OffsiteGoogleClientID ""' "$A/Contents/Info.plist"
expect "stops when the Google client ID is empty" "has no Google client ID" "$SCRIPT" --check "$A" 0.0.1

A="$(make_app sparkle)"
mkdir -p "$A/Contents/Frameworks/Sparkle.framework"
expect "stops when Sparkle is inside" "contains Sparkle" "$SCRIPT" --check "$A" 0.0.1

A="$(make_app debug)"
sign_app "$A" "$T/debug.ents"
expect "stops when the app asks for get-task-allow" "get-task-allow" "$SCRIPT" --check "$A" 0.0.1

A="$(make_app lonely)"
sign_engine "$A" "$T/lonely.ents"; sign_app "$A" "$T/app.ents"
expect "stops when the engine does not inherit the sandbox" "not app-sandbox and inherit only" "$SCRIPT" --check "$A" 0.0.1

A="$(make_app thin-engine)"
cp "$T/thin" "$A/Contents/Helpers/offsite"; sign_engine "$A" "$T/engine.ents"; sign_app "$A" "$T/app.ents"
expect "stops when the engine is not universal" "x86_64 arm64" "$SCRIPT" --check "$A" 0.0.1

A="$(make_app version)"
expect "stops when the version differs" "is 0.0.1, not 0.0.2" "$SCRIPT" --check "$A" 0.0.2

A="$(make_app adhoc)"
expect "stops when everything else is right but the signature is not Apple Distribution" "Apple Distribution" "$SCRIPT" --check "$A" 0.0.1

expect "stops without App Store Connect key ids" "ASC_KEY_ID" env -u ASC_KEY_ID -u ASC_ISSUER_ID "$SCRIPT" 0.0.1
expect "stops when the version is not like 1.2.3" "not a version like 1.2.3" "$SCRIPT" 0.4
expect "stops when the version has letters" "not a version like 1.2.3" "$SCRIPT" 0.4.0-beta

# A checkout with a change that is not committed: the build would match no commit.
R="$T/checkout"; mkdir -p "$R/app/scripts"
cp "$SCRIPT" "$R/app/scripts/"
git -C "$R" init -q && git -C "$R" add . \
    && git -C "$R" -c user.name=test -c user.email=test@example.invalid commit -qm start
echo new > "$R/app/scripts/new-file"
expect "stops when the checkout has a file that is not committed" "not committed" \
    env ASC_KEY_ID=x ASC_ISSUER_ID=y "$R/app/scripts/release-appstore.sh" 0.0.1
rm "$R/app/scripts/new-file"; echo "# changed" >> "$R/app/scripts/release-appstore.sh"
expect "stops when the checkout has a change that is not committed" "not committed" \
    env ASC_KEY_ID=x ASC_ISSUER_ID=y "$R/app/scripts/release-appstore.sh" 0.0.1
exit $fail
