# One Dark active-line body fill

The 12 rows in `one_dark_active_line_browser.jsonl` record computed styles from headless Chromium 159.0.8154.6 on lines marked by the real `highlightActiveLine` extension. The selection has a range head and a separate cursor on different lines. Unmarked lines stay transparent. The rows cover light and dark base paint, One Dark, focus and blur, override precedence, transparent paint, and removal of the theme or active-line extension. The browser checks that reconfiguration preserves the document and selection.

Use `active_line_background` for the fill of lines the host projects with `ViewHighlight::ActiveLine`. This query resolves installed declarations before the stock light or dark fill. `view_color` still reports declarations only. The Rust test compares projected byte offsets and resolved colors. It does not draw lines, measure wrapping or clipping, compare scene pixels, or exercise native focus input.

Replay from the repository root. The capture checks the pinned SHA-512 archives. Blocking `curl` disables download fallback. The browser runs headless without a Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
rg -i microsoft /proc/sys/kernel/osrelease || true
scratch=$(mktemp -d "$HOME/.cache/cm-active-line.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin" "$scratch/tmp"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export TMPDIR="$scratch/tmp" PATH="$scratch/bin:$PATH"
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark "$fx/one_dark_active_line_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_active_line_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests \
    --test theme_one_dark_active_line --test theme_one_dark_view_colors \
    --test theme_one_dark_stock_paint --test theme_one_dark_appearance --test view_highlights
```
