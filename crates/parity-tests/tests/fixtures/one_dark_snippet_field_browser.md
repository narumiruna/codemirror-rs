# One Dark snippet field fill

`@codemirror/autocomplete` 6.20.4 paints non-empty stock snippet fields with `#00000022` in light appearance and `#ffffff22` in dark appearance. `@codemirror/theme-one-dark` 6.1.3 selects dark appearance without replacing that rule. Installing only its syntax highlighter does not change the fill.

The six cases read the computed background of two real snippet marks in headless Chromium 159.0.8154.6. One field is selected and the other is not. Changing the theme preserves both ranges, the document, and the selection. Clearing the snippet removes both marks. The Rust test applies `snippet_field_background` to the existing non-empty snippet ranges. This is an RGBA value, not composited paint. Empty-field position markers, placement, and native rendering are outside this test.

## Replay

Run from the repository root. The local `curl` and `wget` stubs deny downloads. Chromium runs headless without a Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
scratch=$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/cm-one-dark-snippet-field.XXXXXX")
mkdir "$scratch/bin" "$scratch/tmp"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: download blocked" >&2' 'exit 97' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
ln -s curl "$scratch/bin/wget"
export TMPDIR="$scratch/tmp" PATH="$scratch/bin:$PATH" npm_config_offline=true
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf '%s\n' 'WSL detected; no Wayland flag'
fi
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark,@codemirror/autocomplete "$fx/one_dark_snippet_field_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_snippet_field_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests \
    --test theme_one_dark_snippet_field
```

For a behavioral baseline, copy pre-change source into the user cache. Put its `CARGO_TARGET_DIR` and `TMPDIR` in the cache, outside the source copy. Copy the named Rust test and its JSONL into the source copy. In the copied test only, remove the `snippet_field_background` import and replace `let fill = snippet_field_background(&state);` with `let fill = Color::from_rgba32(0);` to represent the absence of a pre-change fill projection. Run the same named test. The ranges match but the first One Dark case expects translucent white instead of no fill.
