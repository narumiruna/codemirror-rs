# Scroll effect mapping through no changes

`view_scroll_empty_mapping.jsonl` records four cases from `@codemirror/view` 6.44.0 and `@codemirror/state` 6.7.6 in headless Chromium 159.0.8154.6. An empty change description preserves the target's range, strategies, and margins. This includes a cursor beyond the document end and a backward range with an anchor beyond the end. Dispatch then clips both oversized targets to a cursor at the document end. The browser's `scrollHandler` intercepts the reveal, so the fixture does not compare scroll offsets, layout, or rendering. The input is ASCII, so its UTF-16 positions equal native UTF-8 byte offsets.

Run from the repository root. The browser runner verifies the view package and its dependencies against the manifest's SHA-512 pins. The download stubs make missing local archives fail. On WSL, use headless Chromium without a Wayland flag.

```sh
set -eu
scratch=$(mktemp -d "$HOME/.cache/codemirror-view-scroll.XXXXXXXX")
mkdir "$scratch/bin" "$scratch/tmp"
for tool in curl wget; do
    printf '%s\n' '#!/bin/sh' 'echo "offline replay: download denied" >&2' 'exit 1' > "$scratch/bin/$tool"
    chmod +x "$scratch/bin/$tool"
done
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf 'WSL: headless Chromium, no Wayland flag\n'
fi
export PATH="$scratch/bin:$PATH" TMPDIR="$scratch/tmp" CARGO_BUILD_JOBS=3
unset CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" @codemirror/view \
    "$fx/view_scroll_empty_mapping.mjs" > "$scratch/replay.jsonl"
cmp "$fx/view_scroll_empty_mapping.jsonl" "$scratch/replay.jsonl"
cargo test --locked --offline -p codemirror-parity-tests --test view_scroll \
    empty_mapping_preserves_scroll_effects_until_dispatch_clips_them -- --exact
```
