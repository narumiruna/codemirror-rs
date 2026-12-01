# One Dark drawn selection fill

`one_dark_selection_focus_browser.jsonl` records the computed background of actual `drawSelection` rectangles in headless Chromium 159.0.8154.6. The capture keeps the document and selection unchanged while it toggles focus and reconfigures light, dark, One Dark, and host rules. It also removes and restores `drawSelection`.

A general selection rule does not replace the stock focused fill. To change the focused fill, declare `ViewColorRole::FocusedSelection`. Extension precedence decides between declarations for the same role. A transparent focused declaration remains transparent. When `drawSelection` is removed, `selection_paint` reports no drawn fill.

The Rust test checks paint metadata, not pixels, browser-native selections, touch handles, or forced colors.

Replay from the repository root. The verifier checks the SHA-512 archives and the npm dependency graph. The capture verifies the archives it uses again. The local download stubs make a missing archive an error. Chromium runs headless without a Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf '%s\n' 'WSL detected; no Wayland flag'
fi
scratch=$(mktemp -d "$HOME/.cache/codemirror-one-dark-replay.XXXXXX")
mkdir "$scratch/bin" "$scratch/tmp"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: download blocked" >&2' 'exit 97' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
ln -s curl "$scratch/bin/wget"
export TMPDIR="$scratch/tmp" PATH="$scratch/bin:$PATH" npm_config_offline=true
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark "$fx/one_dark_selection_focus_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_selection_focus_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests \
    --test theme_one_dark_selection_focus
```
