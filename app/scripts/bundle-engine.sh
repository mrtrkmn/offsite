#!/bin/sh
# Xcode build step: build the Rust engine and put it inside the app.
# Release builds are universal (Apple silicon and Intel) when the Intel Rust
# target is installed (rustup target add x86_64-apple-darwin).
set -eu
export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.cargo/bin:$PATH"
REPO="$SRCROOT/.."
MANIFEST="$REPO/Cargo.toml"
# The App Store target sets OFFSITE_ENGINE_FEATURES=appstore: an engine
# without rclone, iPhone and launchd, built in its own target folder so the
# two engines never overwrite each other's build.
FEATURES="${OFFSITE_ENGINE_FEATURES:-}"
if [ -n "$FEATURES" ]; then
    set -- --no-default-features --features "$FEATURES" --target-dir "$REPO/target/$FEATURES"
    OUT="$REPO/target/$FEATURES"
    UNIVERSAL="$REPO/target/offsite-universal-$FEATURES"
else
    set --
    OUT="$REPO/target"
    UNIVERSAL="$REPO/target/offsite-universal"
fi
if [ "$CONFIGURATION" = "Release" ]; then
    BUILT="$UNIVERSAL"
    built=""
    for target in aarch64-apple-darwin x86_64-apple-darwin; do
        if rustup target list --installed 2>/dev/null | grep -qx "$target"; then
            cargo build --release -p offsite --target "$target" --manifest-path "$MANIFEST" "$@"
            built="$built $OUT/$target/release/offsite"
        fi
    done
    if [ -z "$built" ]; then
        cargo build --release -p offsite --manifest-path "$MANIFEST" "$@"
        built="$OUT/release/offsite"
    fi
    # shellcheck disable=SC2086
    lipo -create -output "$BUILT" $built
else
    cargo build -p offsite --manifest-path "$MANIFEST" "$@"
    BUILT="$OUT/debug/offsite"
fi
HELPERS="$BUILT_PRODUCTS_DIR/$CONTENTS_FOLDER_PATH/Helpers"
mkdir -p "$HELPERS"
cp -f "$BUILT" "$HELPERS/offsite"

IDENTITY="${EXPANDED_CODE_SIGN_IDENTITY:--}"
if [ -n "$FEATURES" ]; then
    # Sandboxed: the engine takes over the app's sandbox and nothing else.
    if [ "$IDENTITY" = "-" ]; then
        codesign --force --sign - --entitlements "$SRCROOT/OffsiteAppStore/Engine.entitlements" "$HELPERS/offsite"
    else
        codesign --force --sign "$IDENTITY" --options runtime --timestamp --entitlements "$SRCROOT/OffsiteAppStore/Engine.entitlements" \
            --identifier io.github.mrtrkmn.offsite.appstore.engine "$HELPERS/offsite"
    fi
elif [ "$IDENTITY" = "-" ]; then
    codesign --force --sign - "$HELPERS/offsite"
else
    # Notarization needs the hardened runtime and a secure timestamp on every
    # executable in the app, the engine included.
    codesign --force --sign "$IDENTITY" --options runtime --timestamp \
        --identifier io.github.mrtrkmn.offsite.engine "$HELPERS/offsite"
fi
