# One Dark drop cursor color

The drop cursor is the insertion marker shown during a drag. It is not the drawn text caret. In the pinned Chromium replay, both markers use One Dark blue when the view theme is installed. Without that theme, the drop cursor is black in both light and dark appearance, but the drawn text caret is light gray in dark appearance. The drop cursor can remain visible when the editor loses focus. A transparent override keeps the marker installed but makes its stroke transparent.

The 12 cases measure the left border color of actual `dropCursor()` and `drawSelection()` elements. They check focus, override priority, a syntax-only install, theme removal, and the removal and return of the drag marker. The Rust test compares the marker and caret paint without changing the document or selection. Use `drop_cursor_color` for an existing marker. The host still supplies drag events, hit tests, visibility, stroke geometry, and drawing. The replay does not accept a drop or compare pixels.

## Replay

Run from the repository root. The `curl` stub blocks downloads if a pinned archive is missing. The capture uses headless Chromium 159.0.8154.6 without a Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
scratch=$(mktemp -d "$HOME/.cache/cm-one-dark-drop-cursor.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin" "$scratch/tmp"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 97' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export TMPDIR="$scratch/tmp" PATH="$scratch/bin:$PATH" npm_config_offline=true
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
grep -i microsoft /proc/sys/kernel/osrelease || true
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark "$fx/one_dark_drop_cursor_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_drop_cursor_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests --test 'theme_one_dark*'
```

For a behavioral baseline, copy the named Rust test and JSONL fixture into a pre-change source copy in the user cache. In the copied test only, replace the `drop_cursor_color` import with `view_color` and replace `marker.map(|_| drop_cursor_color(state))` with `marker.and_then(|_| view_color(state, DropCursor, BorderLeft))`. This uses the old declaration-only lookup. Run the same Cargo command with `--test theme_one_dark_drop_cursor` and separate cache paths for `CARGO_TARGET_DIR` and `TMPDIR`. The old lookup returns `None` instead of `000000ff` in `light`, `dark-only`, `highlight-only`, and `theme-removed`. The old lookup and the new query agree when a declaration supplies the color.
