# One Dark stock controls and hover section paint

The nine rows in `one_dark_controls_browser.jsonl` record computed paint in headless Chromium 159.0.8154.6. The capture mounts the stock Find panel, three sections in one hover tooltip, and a zero-width space with stock special-character highlighting. It reconfigures light appearance, dark appearance, One Dark's view theme and highlighter, and parent text colors. It removes and restores the first hover section without replacing the host. A private browser pipe presses the real Find Next button and releases it outside the button so the selection stays unchanged.

- `button_style` returns the button's inherited text color, vertical gradient, border, and corner radius. Pass the immediate parent's text color and the actual pressed state.
- `tooltip_section_separator` returns the top border for the section's current zero-based index. Do not paint it on the tooltip body or on an independent tooltip.
- `special_char_foreground` returns the stock replacement glyph's text color. Do not use it for a custom renderer that does not draw the stock glyph.

The Rust tests compare paint values, not pixels, native event routing, disabled states, focus outlines, forced colors, or custom CSS applied to the controls. The host still owns layout and rendering.

Replay from the repository root. The capture checks the archives against their SHA-512 pins. Blocking `curl` disables downloads. Chromium runs headless without a Wayland flag.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
rg -i microsoft /proc/sys/kernel/osrelease || true
scratch=$(mktemp -d "$HOME/.cache/cm-theme-controls.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin" "$scratch/tmp"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export TMPDIR="$scratch/tmp" PATH="$scratch/bin:$PATH" npm_config_offline=true
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/search,@codemirror/theme-one-dark "$fx/one_dark_controls_browser.mjs" \
    "$fx/one_dark_controls_driver.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_controls_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests \
    --test theme_one_dark_controls --test theme_one_dark_text_field \
    --test theme_one_dark_tooltip_edges --test theme_one_dark_tooltip_frame \
    --test theme_one_dark_tooltip_surface --test theme_one_dark_panels \
    --test theme_one_dark_stock_paint
```
