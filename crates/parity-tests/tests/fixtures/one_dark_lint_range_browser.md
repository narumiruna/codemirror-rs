# One Dark: active Diagnostics range background

`@codemirror/lint` 6.9.8 sets the active range background to `#ffdd9980` in light appearance and `#86714a80` in dark appearance. `@codemirror/theme-one-dark` 6.1.3 uses that dark rule. Its syntax highlighter alone does not change editor appearance.

The nine cases read the computed background of real `.cm-lintRange-active` marks in headless Chromium 159.0.8154.6. The cases cover opening and closing the panel, changing appearance without replacing the selected row, selecting a point diagnostic and another range, and moving the editor cursor independently. Offsets are UTF-8 bytes. The Rust test pairs `lint_active_range_background` with `lint_panel_active_mark` and checks the ranges, panel state, selection, and fill. The query returns an RGBA declaration; this does not test native rendering, compositing, or styles of other diagnostic marks.

## Replay

Run from the repository root. The local `curl` and `wget` stubs deny downloads. Chromium runs headless without a Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
scratch=$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/cm-one-dark-lint-range.XXXXXX")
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
    @codemirror/theme-one-dark,@codemirror/lint "$fx/one_dark_lint_range_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_lint_range_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests \
    --test theme_one_dark_lint_range
```

For the behavioral baseline, place a copy of the pre-change sources in `$scratch/baseline`. Copy `crates/parity-tests/tests/theme_one_dark_lint_range.rs` and `crates/parity-tests/tests/fixtures/one_dark_lint_range_browser.jsonl` into that copy. In the copied test only, remove the `lint_active_range_background` import and replace `lint_active_range_background(&state)` with `Color::from_rgba32(0)` to represent the absence of a fill query. This keeps the pre-change lint mark logic and checks its result instead of failing on a missing API. Run:

```sh
mkdir -p "$scratch/baseline-target"
(cd "$scratch/baseline" && CARGO_TARGET_DIR="$scratch/baseline-target" \
    TMPDIR="$scratch/tmp" CARGO_BUILD_JOBS=3 cargo test --locked --offline \
    -p codemirror-parity-tests --test theme_one_dark_lint_range)
```

The light case has the correct byte range `5..10` but fails on transparent fill instead of `#ffdd9980`.
