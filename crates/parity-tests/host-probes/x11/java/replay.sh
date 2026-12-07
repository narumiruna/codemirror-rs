#!/usr/bin/env bash
# Run in the GPUI scratch directory prepared by ../replay.sh --build-only.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
install -Dm644 "$here/../wast-xml/main.rs" src/bin/java-fence.rs
install -Dm644 "$here/../wast-xml/direct.rs" src/bin/java-direct.rs
export LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
cargo build --locked --offline --bin java-fence --bin java-direct
for invalid in false true; do
    env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
        timeout 30s "$CARGO_TARGET_DIR/debug/java-direct" java "$invalid" "$here/../../../../languages/tests/fixtures/java_timed_host.jsonl"
done
env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
    timeout 30s "$CARGO_TARGET_DIR/debug/java-fence" java "$here/../../../../languages/tests/fixtures/java_fence_host.jsonl"
