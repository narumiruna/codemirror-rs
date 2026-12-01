# One Dark Find mark paint

`one_dark_search_match_browser.jsonl` records 14 configuration steps in headless Chromium 159.0.8154.6. Real Search marks supply ordinary and selected samples. Two of the three matches are selected, including one in a non-primary, backward selection. The Rust test compares the UTF-16 mark ranges and each mark's fill and outline. It checks light, dark-only, view-only One Dark, independent syntax highlighting, and theme removal. It also checks per-property precedence, explicit transparent fill and outline removal, and panel close and reopen without changing the query, text, or selection.

This comparison measures computed colors and stroke width. It does not compare rendered pixels, glyphs, clipping, or native focus or selection painting. `search_match_paint` resolves paint only; the Search extension supplies the marks.

Replay from the repository root. The loader checks the SHA-512 pins. The `curl` stub blocks downloads. Chromium runs headless without a Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
rg -i microsoft /proc/sys/kernel/osrelease || true
scratch=$(mktemp -d "$HOME/.cache/cm-one-dark-find.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export TMPDIR="$scratch" PATH="$scratch/bin:$PATH"
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/search,@codemirror/theme-one-dark "$fx/one_dark_search_match_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_search_match_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests --test theme_one_dark_search_match
```
