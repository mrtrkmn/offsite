#!/bin/sh
# Makes the crypt test fixtures with real rclone, so the Rust implementation
# in src/crypt.rs is checked against rclone itself. Needs rclone and python3.
#
#   crates/offsite-core/tests/fixtures/crypt/make.sh
#
# Writes plain/ (the files), sealed/ (as rclone's crypt remote stores them,
# password "fixture password", default settings) and names.txt (each plain
# path, a tab, its encrypted path).
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
PLAIN="$HERE/plain"
SEALED="$HERE/sealed"
rm -rf "$PLAIN" "$SEALED" "$HERE/names.txt"
mkdir -p "$PLAIN/dir/sub dir"
: > "$PLAIN/empty"
printf 'hello\n' > "$PLAIN/small.txt"
python3 -I -c 'import sys; sys.stdout.buffer.write(bytes(i % 251 for i in range(65536)))' > "$PLAIN/one-block.bin"
python3 -I -c 'import sys; sys.stdout.buffer.write(bytes(i % 251 for i in range(200000)))' > "$PLAIN/three-blocks.bin"
printf 'özel\n' > "$PLAIN/dir/sub dir/Özel 'quote'.txt"

export RCLONE_CONFIG="$T/rclone.conf"
: > "$RCLONE_CONFIG"
export RCLONE_CONFIG_SEALED_TYPE=crypt
export RCLONE_CONFIG_SEALED_REMOTE="$SEALED"
RCLONE_CONFIG_SEALED_PASSWORD="$(printf 'fixture password' | rclone obscure -)"
export RCLONE_CONFIG_SEALED_PASSWORD
mkdir -p "$SEALED"
rclone copy "$PLAIN" sealed:

(cd "$PLAIN" && find . -mindepth 1 | sed 's#^\./##' | LC_ALL=C sort) | while IFS= read -r rel; do
    rclone cryptdecode --reverse sealed: "$rel" | sed 's/ *	 */	/'
done > "$HERE/names.txt"
