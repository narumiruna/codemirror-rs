#!/usr/bin/env bash
# Run from the scratch directory created by ../replay.sh --build-only.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
install -Dm644 "$here/main.rs" src/bin/parse-wake.rs
export LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
cargo build --offline --locked --bin parse-wake
log=$(mktemp)
trap 'rm -f -- "$log"' EXIT
for phase in scroll edit detach; do
    env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
        timeout 20s "$CARGO_TARGET_DIR/debug/parse-wake" "$phase" >>"$log"
done
diff -u "$here/browser.txt" <(awk '/^parse-wake=/ { sub(/^parse-wake=/,""); print }' "$log")
