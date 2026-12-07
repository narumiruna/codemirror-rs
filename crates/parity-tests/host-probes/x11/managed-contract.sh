#!/usr/bin/env bash
# Supply the local archive directory, Chrome binary, and built native X11 scene directory.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd -- "$here/../../../.." && pwd -P)
archives=$(realpath -- "${1:?local archives}")
export CHROME=$(realpath -- "${2:?Chrome for Testing 159.0.8154.6 binary}")
scratch=$(realpath -- "${3:?built X11 scene directory}")
printf '045558b2f167db04624e36d952496705418a85d87ff9b5fb55a8c40cc59201ae  %s\n' "$CHROME" | sha256sum -c -
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
printf '#!/bin/sh\nexec "$CHROME" --no-sandbox "$@"\n' > "$tmp/chrome"
printf '#!/bin/sh\nexit 1\n' > "$tmp/curl"
chmod +x "$tmp/chrome" "$tmp/curl"
cd -- "$repo"
PATH="$tmp:$PATH" unshare -Urn bash -s -- "$here" "$archives" "$tmp" "$scratch" <<'OFFLINE'
set -euo pipefail
ip link set lo up
capture=crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs
stock=crates/lsp-client/tests/fixtures/managed_stock
node "$capture" "$2" "$3/chrome" @codemirror/lsp-client "$stock.mjs" > "$3/stock.json"
cmp "$stock.json" "$3/stock.json"
public=crates/lsp-client/tests/fixtures/public_plugin
node "$capture" "$2" "$3/chrome" @codemirror/lsp-client,@codemirror/lang-python "$public.mjs" > "$3/public.jsonl"
cmp "$public.jsonl" "$3/public.jsonl"
node "$capture" "$2" "$3/chrome" @codemirror/lsp-client,@codemirror/lang-python \
    "$1/browser-managed-contract.mjs" "$1/managed-driver.mjs" > "$3/contract.txt"
cmp "$1/browser-managed-contract.txt" "$3/contract.txt"
bash "$1/replay.sh" --managed-only "$4"
OFFLINE
