# One Dark highlighter fallback precedence

In the pinned theme, the active and fallback registrations of `oneDarkHighlightStyle` mount the same CSS module. If One Dark is active, the first registration in extension precedence order sets the precedence of its paint. A fallback registration does not emit One Dark token classes when another highlighter is active and One Dark is not. Without active highlighters, only the first fallback participates.

The fixture records 12 reconfigurations of one JavaScript editor in headless Chromium 159.0.8154.6. It samples the rendered keyword and comment, and checks that the document and selection do not change. One Dark's keyword color can win without clearing the competing highlighter's italic declaration. The Rust test supplies the corresponding tags to the installed native highlighter stack. This compares paint values, not glyph pixels or layout.

## Replay

Run from the repository root. The `curl` stub prevents downloads if any archive is missing. Chromium runs headless without a Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
scratch=$(mktemp -d "$HOME/.cache/cm-one-dark-fallback.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin" "$scratch/tmp"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 97' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export TMPDIR="$scratch/tmp" PATH="$scratch/bin:$PATH" npm_config_offline=true
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
grep -i microsoft /proc/sys/kernel/osrelease || true
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark,@codemirror/lang-javascript \
    "$fx/one_dark_highlight_fallback_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_highlight_fallback_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests \
    --test 'theme_one_dark*'
```

To check the regression, run `--test theme_one_dark_highlight_fallback` with the new Rust test and JSONL fixture in a copy of the pre-fix source. Set `CARGO_TARGET_DIR` and `TMPDIR` to separate directories in the user cache. The pre-fix test fails in `fallback-first`, `combined-fallback-first`, and `combined-fallback-high`: the keyword is `2468acff` instead of `c678ddff`.
