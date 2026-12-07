#!/usr/bin/env bash
# In the GPUI scratch project prepared by ../replay.sh --build-only:
# bash <this script> <SRI-pinned archive directory> <Chromium executable>
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
fixtures="$here/../../../tests/fixtures"
pin="$here/../../../../languages/tests/fixtures/stylesheet_worker_pool.jsonl"
capture=$(mktemp)
trap 'rm -f "$capture"' EXIT
node "$fixtures/capture_browser_fixture.mjs" "${1:?archive directory}" "${2:?Chromium executable}" \
    @codemirror/lang-css,@codemirror/lang-less,@codemirror/lang-sass,@codemirror/lang-json "$here/browser.mjs" \
    "$fixtures/capture_static_browser_driver.mjs" >"$capture"
diff --strip-trailing-cr -u "$pin" "$capture"
install -Dm644 "$here/main.rs" src/bin/stylesheet/main.rs
install -m644 "$here/../../../tests/fixtures/stylesheet_handoff.rs" src/bin/stylesheet/
export LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
cargo build --offline --locked --bin stylesheet
for dialect in css less scss sass json; do
    env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
        timeout 30s "$CARGO_TARGET_DIR/debug/stylesheet" \
        "$capture" "$dialect"
done
