# One Dark empty snippet markers

`@codemirror/autocomplete` 6.20.4 renders each empty field of an active snippet as an inline position marker. Its dotted gray left edge is unchanged by `@codemirror/theme-one-dark` 6.1.3. Use `snippet_field_position_style()` for empty ranges and `snippet_field_background(&state)` for non-empty ranges. The host places and draws both.

The nine cases cover light, dark, One Dark, and syntax highlighting alone, then fill, empty, advance, and clear fields in the same snippet. They compare ranges and selections in UTF-8 bytes, including a supplementary character before the fields. Chromium reads the color, height, and margins from real markers at 20 px and 40 px. It verifies the stock dotted edge, text-top alignment, and zero content width. The browser fixture reads the declared stroke width from the matched CSS rule because Chromium rounds computed border widths to device pixels. The native style does not specify rounding, hit testing, or rendered pixels.

## Replay

Run from the repository root. `capture_browser_fixture.mjs` verifies the SHA-512 pins of the requested packages and their dependencies against `docs/codemirror-upstream.json`. It uses cached archives when available and downloads missing archives from the pinned URLs. Chromium runs headless without a Wayland flag, including on WSL.

```sh
set -eu
fx=crates/parity-tests/tests/fixtures
chrome=${CHROME:?Set CHROME to the path of the Chromium executable}
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
archives=${PINNED_ARCHIVES:-$scratch}
replay=$scratch/replay.jsonl
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf '%s\n' 'WSL detected; no Wayland flag'
fi
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark,@codemirror/autocomplete "$fx/one_dark_snippet_position_browser.mjs" > "$replay"
cmp "$fx/one_dark_snippet_position_browser.jsonl" "$replay"
cargo test --locked -p codemirror-parity-tests --test theme_one_dark_snippet_position
```
