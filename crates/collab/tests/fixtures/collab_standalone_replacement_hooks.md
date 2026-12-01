# Standalone Collab filter replacements

`collab_standalone_replacement_hooks.tsv` records two pure state cases from `@codemirror/collab` 6.1.1 and `@codemirror/state` 6.7.6. For a concrete replacement from a transaction filter, the next filter and the extender read a change set bound to the starting document length. They see the default epoch time for a replacement edit and preserve an explicit zero for an effect-only replacement. The extender shares what it read. Both updates can be acknowledged. Rust checks the same behavior through `Collab::apply_local`, with no collaboration extension installed in `EditorState`.

Run from the repository root. This replay uses Chromium 159.0.8154.6 headless without Wayland. Missing local npm archives fail because downloads are denied.

```sh
set -eu
scratch=$(mktemp -d "$HOME/.cache/codemirror-collab-replacement.XXXXXXXX")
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
fixture=crates/collab/tests/fixtures/collab_standalone_replacement_hooks
node "$runner/verify_pinned_modules.mjs" "$archives"
node "$runner/capture_browser_fixture.mjs" "$archives" "$chrome" @codemirror/collab \
    "$fixture.mjs" > "$scratch/replay.tsv"
cmp "$fixture.tsv" "$scratch/replay.tsv"
cargo test --locked --offline -p codemirror-collab --test collab_standalone_replacement_hooks \
    standalone_filter_replacements_are_prepared_before_later_hooks -- --exact
```
