#!/bin/sh
# Xcode build step: build the Rust engine and put it inside the app.
set -eu
export PATH="/opt/homebrew/bin:/usr/local/bin:$HOME/.cargo/bin:$PATH"
REPO="$SRCROOT/.."
if [ "$CONFIGURATION" = "Release" ]; then
    cargo build --release -p offsite --manifest-path "$REPO/Cargo.toml"
    BUILT="$REPO/target/release/offsite"
else
    cargo build -p offsite --manifest-path "$REPO/Cargo.toml"
    BUILT="$REPO/target/debug/offsite"
fi
HELPERS="$BUILT_PRODUCTS_DIR/$CONTENTS_FOLDER_PATH/Helpers"
mkdir -p "$HELPERS"
cp -f "$BUILT" "$HELPERS/offsite"
codesign --force --sign "${EXPANDED_CODE_SIGN_IDENTITY:--}" "$HELPERS/offsite"
