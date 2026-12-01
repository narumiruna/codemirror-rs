# One Dark text field paint

The 10 rows in `one_dark_text_field_browser.jsonl` record paint for the installed Find and Replace fields in the top Search panel and the installed Go to line field in the bottom dialog. Headless Chromium 159.0.8154.6 measured each field's text, own background, and four border edges. The replay changes light and dark appearance, view and syntax layers, and panel and immediate parent colors. It checks that the document, selection, fields, values, and Go to line focus stay unchanged across reconfiguration.

Use `text_field_style` for the stock paint. Pass the immediate parent's text and own background, not the outer panel's colors. A transparent parent leaves the dark field transparent and lets the outer panel show through. The query does not calculate a composite color. The Rust test verifies paint values, not platform focus outlines, caret paint, geometry, or native widget input. The host still owns painting and input.

Replay from the repository root. The capture checks the SHA-512 pins; blocking `curl` disables download fallback. Chromium runs headless without a Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
rg -i microsoft /proc/sys/kernel/osrelease || true
scratch=$(mktemp -d "$HOME/.cache/cm-text-field.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin" "$scratch/tmp"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export TMPDIR="$scratch/tmp" PATH="$scratch/bin:$PATH"
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/search,@codemirror/theme-one-dark "$fx/one_dark_text_field_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_text_field_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests \
    --test theme_one_dark_text_field --test theme_one_dark_panels \
    --test theme_one_dark_view_colors --test theme_one_dark_appearance --test theme_one_dark_stock_paint
```
