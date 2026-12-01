# One Dark selection-match overlay

The eight cases use the pinned One Dark, Search, and View packages in headless Chromium 159.0.8154.6. The browser opens the real Find panel and reads computed paint on the real selection-match marks. It checks partial and exact overlap, high- and low-priority overrides, light and dark defaults, panel closure, and theme removal. The nested selection-match fill is transparent, but its outline still applies.

The Rust test projects both sets of marks, then resolves the paint for each fragment. `selection_match_paint` returns the stock Search fill when no override applies. Pass `inside_find` only for fragments rendered inside a Find mark. The query does not lay out, split, or draw marks. `match_paint` still reports only the installed declarations. This test does not compare pixels or change how any host renders the marks.

Replay from the repository root. Blocking `curl` makes missing archives fail instead of downloading. The capture uses headless Chromium without a Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
rg -i microsoft /proc/sys/kernel/osrelease || true
scratch=$(mktemp -d "$HOME/.cache/cm-selection-match-overlay.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin" "$scratch/tmp"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export TMPDIR="$scratch/tmp" PATH="$scratch/bin:$PATH"
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark,@codemirror/search "$fx/one_dark_selection_match_overlay.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_selection_match_overlay.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests \
    --test theme_one_dark_selection_match_overlay --test theme_one_dark_match_paint --test theme_one_dark_stock_paint
```
