# Standalone Collab receipt filter replacements

[`collab_receipt_replacement_hooks.tsv`](collab_receipt_replacement_hooks.tsv) records two cases from `@codemirror/collab` 6.1.1 and `@codemirror/state` 6.7.6. For an empty receipt, a filter returns a same-text replacement without a time. For an acknowledgement, it returns an effect-only transaction with a time of zero. Both replacements drop the receipt annotation. The next filter and the extender see changes bound to the starting document length. They also see the default epoch time or the explicit zero. The extender records those observations in a shared effect.

The replacement leaves the original update queued at version 7. The host retries the original echo, receives a peer insertion, and acknowledges the rebased replacement. The rows check the peer edit's geometry and no-history policy, the cursor position, the rebased wire edit, and the retained origin. The [Rust test](../collab_receipt_replacement_hooks.rs) runs without a Collab extension installed. It also checks that an echo with wrong bytes runs no transaction filters and that the retained origin can read its historical queues after acknowledgement.

## Replay

Run from the repository root. The verifier checks all 64 local archives by SHA-512. Missing archives fail because downloads are denied. The browser runner uses Chromium 159.0.8154.6 in headless mode without a Wayland flag.

```sh
set -eu
scratch=$(mktemp -d "$HOME/.cache/codemirror-collab-receipt-drafts.XXXXXXXX")
mkdir -p "$scratch/bin" "$scratch/tmp"
for tool in curl wget; do
    printf '%s\n' '#!/bin/sh' 'echo "offline replay: download denied" >&2' 'exit 1' > "$scratch/bin/$tool"
    chmod +x "$scratch/bin/$tool"
done
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf 'WSL: headless Chromium, no Wayland flag\n'
fi
export PATH="$scratch/bin:$PATH" TMPDIR="$scratch/tmp" npm_config_offline=true CARGO_BUILD_JOBS=3
unset CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR CARGO_BUILD_BUILD_DIR
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
runner=crates/parity-tests/tests/fixtures
fixture=crates/collab/tests/fixtures/collab_receipt_replacement_hooks
node "$runner/verify_pinned_modules.mjs" "$archives"
node "$runner/capture_browser_fixture.mjs" "$archives" "$chrome" @codemirror/collab \
    "$fixture.mjs" > "$scratch/replay.tsv"
cmp "$fixture.tsv" "$scratch/replay.tsv"
cargo test --locked --offline -p codemirror-collab --test collab_receipt_replacement_hooks \
    standalone_receipt_filter_replacements_are_prepared_before_later_hooks -- --exact
```

To test the pre-fix behavior, copy the Rust test and its TSV to the same paths in a separate pre-fix checkout under `$HOME/.cache`. Run the same Cargo command there with `CARGO_TARGET_DIR="$scratch/baseline-target"`. The test compiles and fails at the trace comparison: both outer hooks report `unbound:missing` on the empty receipt and `unbound:zero` on the acknowledgement. The original receipt and the final origins are already bound in both cases.
