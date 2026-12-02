# One Dark empty snippet marker layout

Use `snippet_field_position_layout(inline_left, text_top, font_size_px, device_scale)` for an empty range in the active snippet session. Pass the physical left of the marker's inline margin box and the measured top of the surrounding text, in logical pixels. Add `advance_px` to the inline run without clamping it to zero. Draw a dotted stroke with `color` in `bounds`. For a visible marker, use `contains(x, y)` to test its box, including gaps between dots. Map a hit to the range's byte position. The host still shapes text, lays out rows, clips the box, and routes pointer input.

The pinned `@codemirror/autocomplete` 6.20.4 and `@codemirror/view` 6.44.0 editor places three empty markers after a supplementary character. The replay uses `@codemirror/theme-one-dark` 6.1.3 at 20 px, removes it and uses 60 px, then clears the snippet. It checks layout against adjacent text, position queries on a dot and a gap, and screenshot pixels at device scales 1 and 2. The Rust test applies the layout to active snippet fields, routes hits to UTF-8 positions, and draws the markers into a software buffer. It compares the stroke and adjacent background columns, including their removal. Exact pixels are checked for these sizes and scales, not for arbitrary native renderers, text shaping, wrapped rows, or platform pointer events.

## Replay

Run from the repository root. The capture verifies archive SHA-512 pins against `docs/codemirror-upstream.json` and drives headless Chromium through its private debugging pipe. It does not need a Wayland connection.

```sh
set -eu
fx=crates/parity-tests/tests/fixtures
chrome=${CHROME:?Set CHROME to the path of the Chromium executable}
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
archives=${PINNED_ARCHIVES:-$scratch}
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark,@codemirror/autocomplete \
    "$fx/one_dark_snippet_layout_browser.mjs" "$fx/one_dark_snippet_layout_driver.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_snippet_layout_browser.jsonl" "$scratch/replay.jsonl"
cargo test --locked -p codemirror-theme-one-dark
cargo test --locked -p codemirror-parity-tests --test theme_one_dark_snippet_layout --test theme_one_dark_snippet_position
```
