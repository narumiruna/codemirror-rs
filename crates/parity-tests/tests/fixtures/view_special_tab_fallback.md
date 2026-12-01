# Special-character tab fallback

The fixture uses `@codemirror/view` 6.44.0 and `@codemirror/state` 6.7.6. It disables CSS tab-size detection to exercise the browser's fallback. It records replacement ranges as original UTF-8 byte offsets and tab widths as counts of default character widths.

A tab that follows a zero-width joiner can be part of a text cluster. The tab still gets a replacement, but it does not reset the text column used to size later tabs. The regression covers a supplementary character, chained joiners and tabs, CRLF, and two tab sizes. The Rust test checks replacement ranges and column counts, not the host's pixel layout or rendering.

Run from the repository root with existing archives and Chromium 159.0.8154.6. The download stubs make missing archives fail. The browser runner uses headless Chromium without a Wayland flag.

```sh
set -eu
scratch=$(mktemp -d "$HOME/.cache/codemirror-view-tab-cluster.XXXXXXXX")
mkdir "$scratch/bin" "$scratch/tmp"
for tool in curl wget; do
    printf '%s\n' '#!/bin/sh' 'echo "offline replay: download denied" >&2' 'exit 1' > "$scratch/bin/$tool"
    chmod +x "$scratch/bin/$tool"
done
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf 'WSL: headless Chromium, no Wayland flag\n'
fi
export PATH="$scratch/bin:$PATH" TMPDIR="$scratch/tmp" npm_config_offline=true CARGO_BUILD_JOBS=3
unset CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" @codemirror/view \
    "$fx/view_special_tab_fallback.mjs" > "$scratch/browser.jsonl"
cmp "$fx/view_special_tab_fallback.jsonl" "$scratch/browser.jsonl"
cargo test --locked --offline -p codemirror-parity-tests \
    --test view_special_tab_fallback --test view_special_chars_config \
    --test view_matches --test view_rectangle_line_projection
```
