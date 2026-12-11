#!/bin/sh
# Xcode build step: build the Rust engine and put it inside the app.
# Release builds are universal (Apple silicon and Intel) when the Intel Rust
# target is installed (rustup target add x86_64-apple-darwin).
set -eu
export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.cargo/bin:$PATH"
REPO="$SRCROOT/.."
MANIFEST="$REPO/Cargo.toml"
if [ "$CONFIGURATION" = "Release" ]; then
    BUILT="$REPO/target/offsite-universal"
    built=""
    for target in aarch64-apple-darwin x86_64-apple-darwin; do
        if rustup target list --installed 2>/dev/null | grep -qx "$target"; then
            cargo build --release -p offsite --target "$target" --manifest-path "$MANIFEST"
            built="$built $REPO/target/$target/release/offsite"
        fi
    done
    if [ -z "$built" ]; then
        cargo build --release -p offsite --manifest-path "$MANIFEST"
        built="$REPO/target/release/offsite"
    fi
    # shellcheck disable=SC2086
    lipo -create -output "$BUILT" $built
else
    cargo build -p offsite --manifest-path "$MANIFEST"
    BUILT="$REPO/target/debug/offsite"
fi
HELPERS="$BUILT_PRODUCTS_DIR/$CONTENTS_FOLDER_PATH/Helpers"
mkdir -p "$HELPERS"
cp -f "$BUILT" "$HELPERS/offsite"

IDENTITY="${EXPANDED_CODE_SIGN_IDENTITY:--}"
if [ "$IDENTITY" = "-" ]; then
    codesign --force --sign - "$HELPERS/offsite"
else
    # Notarization needs the hardened runtime and a secure timestamp on every
    # executable in the app, the engine included.
    codesign --force --sign "$IDENTITY" --options runtime --timestamp \
        --identifier io.github.mrtrkmn.offsite.engine "$HELPERS/offsite"
fi
