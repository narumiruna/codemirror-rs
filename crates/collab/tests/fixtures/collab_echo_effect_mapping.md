# Incoming effects and the wire echo

With `@codemirror/collab` 6.1.1 and `@codemirror/state` 6.7.6, a receipt maps an incoming effect through the echo's change set, not the local update's change set. Both echoes acknowledge the same effect-only update. The canonical echo has one unchanged section. The split echo has four unchanged sections and is not empty according to CodeMirror. The test mapper drops the effect for the canonical echo. For the split echo, it keeps the effect and then maps it through the pending insertion to byte 4.

The [Rust test](../collab_echo_effect_mapping.rs) also checks that a mismatched echo does not call the mapper or change the session. These cases exercise installed Collab in memory. They do not test a transport or run live peers.

## Replay

Run from the repository root. For a baseline, first copy the pre-change working tree without `.git` or `target` to a directory under `$HOME/.cache`. Copy the Rust test and TSV below into that snapshot at their original paths.

```sh
set -eu
scratch=$(mktemp -d "$HOME/.cache/codemirror-collab-echo.XXXXXXXX")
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
fixture=crates/collab/tests/fixtures/collab_echo_effect_mapping
node "$runner/verify_pinned_modules.mjs" "$archives"
node "$runner/capture_browser_fixture.mjs" "$archives" "$chrome" @codemirror/collab \
    "$fixture.mjs" > "$scratch/replay.tsv"
cmp "$fixture.tsv" "$scratch/replay.tsv"
cargo test --locked --offline -p codemirror-collab --test collab_echo_effect_mapping \
    -- inbound_effect_mapping_uses_the_wire_echo_not_the_local_edit --exact
```

For the baseline Cargo run, use the same environment and command from the snapshot root with `CARGO_TARGET_DIR="$scratch/baseline-target"`. Both the baseline and live tree pass. No production change was necessary.
