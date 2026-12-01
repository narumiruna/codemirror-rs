# One Dark selection handle fill

The stem and round knob of a stock iOS `drawSelection` handle use the editor's text color. With One Dark this is ivory, not the blue caret color. An editor foreground override also changes the handle fill. Removing the theme restores the inherited host text color.

The six cases measure actual selection handle elements in headless Chromium 159.0.8154.6. The capture forces the pinned view's iOS detection branch before importing it; it does not test WebKit or touch interaction. The Rust test compares paint for existing start and end markers. It also checks that disabling handles or removing `drawSelection` removes those markers without editing the document or changing the selection. `selection_handle_color` does not create markers or resolve their layout.

## Replay

Run from the repository root. The local `curl` and `wget` stubs deny downloads. Chromium runs headless without a Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
scratch=$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/cm-one-dark-selection-handle.XXXXXX")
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
    @codemirror/theme-one-dark "$fx/one_dark_selection_handle_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_selection_handle_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests \
    --test theme_one_dark_selection_handle
```

For a behavioral baseline, place the pre-change source, its `CARGO_TARGET_DIR`, and its `TMPDIR` in separate user cache directories. Copy the named Rust test and JSONL into the source copy. In the copied test only, replace the `selection_handle_color` import with `view_color`, remove `let host = color(&setup["hostColor"]);`, and use `view_color(&state, Editor, Foreground).map(css_rgb)` to compute `fill`. Run the same named Cargo test. The declaration-only query reports no fill in the `light` and `theme-removed` cases, where Chromium shows the inherited host color on both handles.
