#!/usr/bin/env bash
# From the GPUI scratch directory used by ../replay.sh --build-only.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
install -Dm644 "$here/retained.rs" src/bin/lint-retained.rs
env LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}" CARGO_TARGET_DIR="$PWD/target" \
    cargo build --offline --locked --bin lint-retained
log=$(mktemp)
trap 'rm -f -- "$log"' EXIT
for phase in scroll edit remove destroy edit-destroy; do
    env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
        timeout 30s ./target/debug/lint-retained "$phase" >>"$log"
done
diff -u "$here/../../../../lint/tests/fixtures/lint_retained_source.txt" "$log"
