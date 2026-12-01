# Editor root focus outline

`one_dark_focus_outline_browser.jsonl` records 15 cases from headless Chromium 159.0.8154.6 and the packages pinned in `docs/codemirror-upstream.json`. The browser moves focus between the editor content, the real Find field, and an outside button. It measures the computed outline of the editor root, checks that the content element does not draw another outline, and checks that reconfiguration preserves the document and selection.

Use `editor_focus_outline(state, focused)` for the root outline. Pass `false` when a panel control has focus. Focused light, dark, and One Dark editors have the same stock `1px dotted #212121` outline. A typed override replaces the whole outline; the first declaration in extension precedence order wins. If an override hides the outline, the host must provide another visible focus indicator.

The Rust test supplies focus through the native `EditorView`. The comparison checks style, width, and color, not pixels, outline offsets, platform control focus rings, forced colors, keyboard navigation, or accessibility conformance. The browser cases use programmatic focus.

Replay from the repository root. The capture script verifies each loaded archive against its SHA-512 pin. Blocking `curl` prevents downloads. Chromium runs headless without a Wayland flag.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
rg -i microsoft /proc/sys/kernel/osrelease || true
scratch=$(mktemp -d "$HOME/.cache/cm-focus-outline.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export TMPDIR="$scratch" PATH="$scratch/bin:$PATH" npm_config_offline=true
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/search,@codemirror/theme-one-dark "$fx/one_dark_focus_outline_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fx/one_dark_focus_outline_browser.jsonl" "$scratch/replay.jsonl"
unset CARGO_TARGET_DIR
CARGO_BUILD_JOBS=3 cargo test --locked --offline -p codemirror-parity-tests --test theme_one_dark_focus_outline
```
