#!/usr/bin/env bash
# replay.sh <x11 probe build directory> <archive-root> <chrome-executable>
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd -- "$here/../../../../.." && pwd -P)
build=$(realpath -- "$1"); archives=$(realpath -- "$2"); chrome=$(realpath -- "$3")
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
cd -- "$scratch"
# The setup host's locked GPUI dependencies and current local codemirror-rs.
grep -Fq "path = \"$repo/crates/codemirror\"" "$build/Cargo.toml"
cp -- "$build/Cargo.toml" "$build/Cargo.lock" .
ln -s -- "$build/target" target
mkdir link
for lib in libxkbcommon libxkbcommon-x11; do
    if [[ ! -f $(cc -print-file-name="$lib.so") ]]; then
        ln -s -- "$(cc -print-file-name="$lib.so.0")" "link/$lib.so"
    fi
done
for mode in schema keyword; do
    node "$here/prepare.mjs" "$scratch" "$mode"
    node "$repo/crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs" "$archives" "$chrome" \
        codemirror,@codemirror/lang-sql "$scratch/browser.mjs" "$scratch/sql-driver.mjs" >browser.txt
    diff -u <(tr -d '\r' <"$here/browser.txt") browser.txt
    env LIBRARY_PATH="$scratch/link${LIBRARY_PATH:+:$LIBRARY_PATH}" cargo build --locked --offline --bin sql_scene
    bash replay.sh --sql
    echo "SQL $mode pick matches Chromium"
done
