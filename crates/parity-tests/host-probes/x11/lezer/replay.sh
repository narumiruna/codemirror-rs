#!/usr/bin/env bash
# Run in the GPUI scratch directory prepared by ../replay.sh --build-only.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
install -Dm644 "$here/main.rs" src/bin/lezer-fence.rs
install -Dm644 "$here/standalone.rs" src/bin/lezer-standalone.rs
export LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
cargo build --offline --locked --bin lezer-fence --bin lezer-standalone
log=$(mktemp)
trap 'rm -f -- "$log"' EXIT
env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
    timeout 20s "$CARGO_TARGET_DIR/debug/lezer-fence" >"$log"
node --input-type=module - "$here/../../../../languages/tests/fixtures/lezer_mount_cutoffs.json" "$log" <<'JS'
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const [pin, log] = process.argv.slice(2);
const {fence} = JSON.parse(readFileSync(pin));
const stages = {initial:fence.initial, edited:fence.edited, eof:fence.wakes[0], retained:fence.initial};
assert.deepEqual(readFileSync(log,'utf8').split('\n').filter(row=>row.startsWith('lezer=')),
    Object.entries(stages).map(([key,s])=>`lezer=${key} ${JSON.stringify([s.coverage,s.services])}`));
JS
env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
    timeout 20s "$CARGO_TARGET_DIR/debug/lezer-standalone" >"$log"
node --input-type=module - "$here/../../../../languages/tests/fixtures/lezer_private_publication.jsonl" "$log" <<'JS'
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const [pin,log]=process.argv.slice(2);
const row=readFileSync(pin,'utf8').trim().split('\n').map(s=>JSON.parse(s)).find(s=>s.mode==='complete'&&!s.strict);
assert.deepEqual(readFileSync(log,'utf8').split('\n').filter(s=>s.startsWith('standalone=')),
    ['standalone='+JSON.stringify(row.selected)]);
JS
