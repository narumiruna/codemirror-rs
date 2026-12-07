#!/usr/bin/env bash
# Run in the GPUI scratch directory prepared by ../replay.sh --build-only.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
install -Dm644 "$here/main.rs" src/bin/wast-xml-fence.rs
export LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
install -Dm644 "$here/direct.rs" src/bin/wast-xml-direct.rs
cargo build --offline --locked --bin wast-xml-fence --bin wast-xml-direct
for language in wast xml rust json yaml yaml-mixed yaml-recovered; do
    direct=wast_xml_timed_host; fence=wast_xml_mounts
    if [[ $language == rust ]]; then direct=rust_timed_host; fence=rust_fence_host; fi
    if [[ $language == json || $language == yaml ]]; then direct=${language}_direct_host; fi
    if [[ $language == yaml-* ]]; then direct=${language//-/_}_direct_host; fi
    for invalid in false true; do
        if [[ $language == yaml-recovered && $invalid == true ]]; then continue; fi
        env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
            timeout 30s "$CARGO_TARGET_DIR/debug/wast-xml-direct" "$language" "$invalid" \
            "$here/../../../../languages/tests/fixtures/$direct.jsonl"
    done
    if [[ $language == json || $language == yaml* ]]; then continue; fi
    env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
        timeout 30s "$CARGO_TARGET_DIR/debug/wast-xml-fence" "$language" \
        "$here/../../../../languages/tests/fixtures/$fence.jsonl"
done
