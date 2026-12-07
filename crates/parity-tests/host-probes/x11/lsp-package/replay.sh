#!/usr/bin/env bash
# Run from a coherent source snapshot. Supply local pins and trusted peer executables.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd -P)
repo=$(cd "$here/../../../../.." && pwd -P)
archives=$(realpath "${1:?archive root}")
export CHROME=$(realpath "${2:?Chrome for Testing binary}")
export NODE=$(realpath "$(command -v node)")
: "${RUFF:?absolute Ruff 0.14.10 executable}" "${TY:?absolute ty 0.0.109 executable}"
scratch=$(mktemp -d "${TMPDIR:-/tmp}/packaged-lsp.XXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
export CARGO_TARGET_DIR=$(realpath -m "${CARGO_TARGET_DIR:-$scratch/build}")
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cd "$repo"
# Use a fresh packaging output even when sharing compiled registry dependencies.
CARGO_TARGET_DIR="$scratch/bundle" uv run python scripts/package_crate.py package --allow-dirty --no-verify --locked --offline
archives_rs=("$scratch"/bundle/package/*.crate)
[[ ${#archives_rs[@]} == 1 ]]
sha256sum "${archives_rs[0]}"
uv run python "$here/prepare.py" "$here" "$scratch" "${archives_rs[0]}"
# Oracle scripts belong to the fixtures, never to the shipped LSP implementation.
lsp_src="$scratch/crates/codemirror/components/lsp-client/src"
test -z "$(find "$lsp_src" -type f ! -name '*.rs' -print -quit)"
cd "$scratch/crates/host"
cp "$repo/crates/view/native/Cargo.lock" Cargo.lock
cargo metadata --offline --format-version 1 > "$scratch/graph.json"
uv run python - "$scratch/graph.json" "$scratch/crates" <<'PY'
import json, sys
from pathlib import Path
packages = json.loads(Path(sys.argv[1]).read_text())['packages']
assert not any(p['name'] in {'rquickjs', 'rquickjs-core', 'rquickjs-sys', 'quick-js', 'libquickjs-sys', 'boa_engine', 'deno_core', 'v8'} for p in packages)
local = {p['name']:Path(p['manifest_path']).parent for p in packages if p['source'] is None}
root = Path(sys.argv[2])
assert local == {'codemirror-rs':root/'codemirror', 'codemirror-native-lsp-docs':root/'lsp-client/native', 'packaged-lsp-host':root/'host'}, local
PY
mkdir "$scratch/link"
for lib in libxkbcommon libxkbcommon-x11; do
    if ! [[ -f $(cc -print-file-name="$lib.so") ]]; then ln -s "$(cc -print-file-name="$lib.so.0")" "$scratch/link/$lib.so"; fi
done
export LIBRARY_PATH="$scratch/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
# Exercise the packaged default API without an executable search path or child processes.
# Run as the regular user: root would bypass RLIMIT_NPROC.
test "$(id -u)" != 0
cargo test --locked --offline --test public_plugin --no-run --message-format=json > "$scratch/build.jsonl"
plugin=$(uv run python -c 'import json, sys; print(next(r["executable"] for r in map(json.loads, open(sys.argv[1])) if r.get("target", {}).get("name") == "public_plugin" and r.get("executable")))' "$scratch/build.jsonl")
prlimit --nproc=1:1 -- env -i PATH= "$plugin" stock_ --test-threads=1
unshare -Urn cargo test --locked --offline --tests -- --include-ignored
cargo build --locked --offline --bin packaged-lsp-host
mkdir -p "$scratch/target/debug"
cp "$CARGO_TARGET_DIR/debug/packaged-lsp-host" "$scratch/target/debug/codemirror-native-gpui-probe"
bash "$here/../managed-contract.sh" "$archives" "$CHROME" "$scratch"
cc -Wall -Wextra -Werror "$here/input.c" -lX11 -l:libXtst.so.6 -o "$scratch/input"
printf '#!/bin/sh\nexec "$CHROME" --no-sandbox "$@"\n' > "$scratch/chrome"
printf '#!/bin/sh\nexit 1\n' > "$scratch/curl"
chmod +x "$scratch/chrome" "$scratch/curl"
cd "$scratch"
PATH="$scratch:$PATH" unshare -Urn bash -se -- "$repo" "$archives" "$here" <<'OFFLINE'
ip link set lo up
node crates/host/tests/fixtures/marked_browser.mjs > matrix-oracle.mjs
node "$1/crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs" "$2" "$PWD/chrome" @codemirror/lsp-client "$PWD/matrix-oracle.mjs" | tee matrix.txt
grep -Fx "stock matrix: $(wc -l < crates/host/tests/fixtures/marked_matrix.jsonl)" matrix.txt
node "$1/crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs" "$2" "$PWD/chrome" @codemirror/lsp-client "$3/browser.mjs" "$3/browser-driver.mjs" > chromium.txt
cmp chromium.txt "$3/links.txt"
env -u WAYLAND_DISPLAY xvfb-run -a -s '-screen 0 1024x768x24 +extension XTEST' bash -se <<'WINDOW'
timeout 15s ./target/debug/codemirror-native-gpui-probe --commands > commands.log 2>&1 &
commands=$!
trap 'kill "$commands" 2>/dev/null || :; tail -15 commands.log' EXIT
for attempt in {1..60}; do
    id=$(xwininfo -name 'packaged commands' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -z $id ]] || break
    sleep .05
done
./input "${id:?missing command editor}" commands
wait "$commands"
node --input-type=module - crates/host/tests/fixtures/managed_stock.json <<'COMMANDS'
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const pin=JSON.parse(readFileSync(process.argv[2]));
const rows=readFileSync('commands.log','utf8').split('\n');
for (const mode of ['legacy','current']) {
    const prefix='bundle='+mode+' ';
    const {diagnostics,diagnosticCapability}=pin.bundles[mode];
    assert.deepEqual(JSON.parse(rows.find(r=>r.startsWith(prefix)).slice(prefix.length)),{diagnostics,diagnosticCapability});
}
assert.deepEqual(JSON.parse(rows.find(r=>r.startsWith('commands=')).slice(9)),pin.commands);
COMMANDS
trap - EXIT
WINDOW
env -u WAYLAND_DISPLAY xvfb-run -a -s '-screen 0 1024x768x24 +extension XTEST' bash -se <<'WINDOW'
timeout 15s ./target/debug/codemirror-native-gpui-probe > native.log 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || :; tail -15 native.log' EXIT
for attempt in {1..60}; do
    id=$(xwininfo -name 'packaged documentation' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -z $id ]] || break
    sleep .05
done
./input "${id:?missing window}"
wait "$pid"
grep '^activated=' native.log | diff -u chromium.txt -
WINDOW
OFFLINE
