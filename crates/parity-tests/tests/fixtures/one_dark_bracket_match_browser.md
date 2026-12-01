# One Dark stock bracket paint

`one_dark_bracket_match_browser.jsonl` records 11 cases from headless Chromium 159.0.8154.6 and the packages pinned in `docs/codemirror-upstream.json`. The browser installs the real `bracketMatching()` extension and measures the fill and outline on its matching and nonmatching bracket marks. It checks focus and blur, light and dark defaults, One Dark and host overrides, explicit resets, and removal and restoration of the matcher. It checks that reconfiguration preserves the document and selection.

The Rust test compares the native marks and resolved paint. An absent native fill and an explicit transparent fill both compute as transparent in the browser. The test checks those native values separately. The test does not compare renderer pixels or model equal-priority CSS base stylesheet order. The native query treats the stock rule as a fallback for the focused role.

Replay from the repository root. The capture script verifies every loaded archive against its SHA-512 pin. Blocking `curl` makes a missing archive an error instead of a download. Chromium runs headless without a Wayland flag.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
rg -i microsoft /proc/sys/kernel/osrelease || true
scratch=$(mktemp -d "$HOME/.cache/cm-bracket-paint.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export TMPDIR="$scratch" PATH="$scratch/bin:$PATH" npm_config_offline=true
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark "$fx/one_dark_bracket_match_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_bracket_match_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests --test theme_one_dark_bracket_match
```
