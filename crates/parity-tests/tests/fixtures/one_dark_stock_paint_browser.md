# One Dark stock paint

`one_dark_stock_paint_browser.jsonl` records 19 rows from headless Chromium 159.0.8154.6 and the packages pinned in `docs/codemirror-upstream.json`. The browser mounts real CodeMirror views. It measures drawn selection and cursor elements, reads native `caret-color` and `::selection`, and checks a fold placeholder and an active line-number gutter. It reads the computed style of every rendered fragment of each sampled Markdown token. It also checks that theme reconfiguration preserves the document and selection.

The Rust test compares the paint values and native projections. It tests light, dark-only, and One Dark paint; removal of `drawSelection`; and bare, split, combined, and removed Markdown installs. A transparent computed `::selection` alone does not distinguish an unstyled browser selection from a suppressed one. The Rust query distinguishes them: `None` leaves the native background to the host, and an explicit transparent color suppresses it. This fixture does not compare pixels, animation, native input, or platform-specific browser behavior.

Replay from the repository root. The capture script checks all loaded archives against their SHA-512 pins. Blocking `curl` makes a missing archive an error instead of a download. The browser runs headless with no Wayland flag, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
rg -i microsoft /proc/sys/kernel/osrelease || true
scratch=$(mktemp -d "$HOME/.cache/cm-stock-paint.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export TMPDIR="$scratch" PATH="$scratch/bin:$PATH"
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark,@codemirror/lang-markdown "$fx/one_dark_stock_paint_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_stock_paint_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests --test theme_one_dark_stock_paint
```
