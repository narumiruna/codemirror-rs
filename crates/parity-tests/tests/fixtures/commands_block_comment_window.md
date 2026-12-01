# Block uncomment at the marker search limit

`commands_block_comment_window.jsonl` records `blockUncomment` from `@codemirror/commands` 6.11.2 in headless Chromium 159.0.8154.6. A selection longer than 100 UTF-16 units uses a 50-unit window at each end to find markers. CRLF counts as one unit. If the opening marker ends at unit 49, uncommenting can also remove the CRLF at unit 50. If the marker ends at unit 50, uncommenting removes the markers but keeps the entire CRLF. If it ends at unit 51, the command does not dispatch. The fixture checks edits and selection in original UTF-8 bytes. It uses a real `EditorView` but does not check layout or keyboard handling.

Replay from the repository root. The stubs deny downloads if a pinned archive is missing.

```sh
set -eu
scratch=$(mktemp -d "$HOME/.cache/codemirror-commands-comment-window.XXXXXXXX")
mkdir "$scratch/bin" "$scratch/tmp"
for tool in curl wget; do
    printf '%s\n' '#!/bin/sh' 'echo "offline replay: download denied" >&2' 'exit 1' > "$scratch/bin/$tool"
    chmod +x "$scratch/bin/$tool"
done
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf 'WSL: headless Chromium, no Wayland flag\n'
fi
unset WAYLAND_DISPLAY CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR
export PATH="$scratch/bin:$PATH" TMPDIR="$scratch/tmp" npm_config_offline=true CARGO_BUILD_JOBS=3
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" @codemirror/commands \
    "$fx/commands_block_comment_window.mjs" > "$scratch/replay.jsonl"
cmp "$fx/commands_block_comment_window.jsonl" "$scratch/replay.jsonl"
cargo test --locked --offline -p codemirror-parity-tests --test commands_block_comment_recovery
```
