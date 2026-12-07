#!/usr/bin/env bash
# Run from the X11 probe build directory after ../replay.sh --build-only.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
install -Dm644 "$here/../wast-xml/main.rs" src/bin/cpp-fence.rs
export LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
cargo build --locked --offline --bin cpp-fence
env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
    timeout 30s "$CARGO_TARGET_DIR/debug/cpp-fence" cpp "$here/../../../../languages/tests/fixtures/cpp_fence_host.jsonl"
