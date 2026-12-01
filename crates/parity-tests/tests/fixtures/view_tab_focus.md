# Tab focus mode

`view_tab_focus.jsonl` records eight scenarios in headless Chromium 159.0.8154.6 with `@codemirror/view` 6.44.0 and `@codemirror/state` 6.7.6. The fixture sends synthetic key-down events and records the editor callbacks that ran and whether the editor canceled the event. It does not measure actual focus movement.

The native host passes routed keys through `HostEvent::keydown` with monotonic timestamps. If Tab focus mode is active, the editor leaves Tab and Shift+Tab unhandled, skips its observers and handlers, and does not consume a pending key sequence. The host applies its normal focus order. An unhandled Escape opens a two-second window. Other nonmodifier keys end the window. The host still owns event routing, composition filtering, and focus movement.

Replay from the repository root. The runner verifies the local archives with SHA-512. If an archive is missing, the blocked `curl` prevents a download. Headless mode uses no Wayland flags, including on WSL.

```sh
set -eu
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
uname -r
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
scratch=$(mktemp -d "$HOME/.cache/codemirror-view-tab-focus.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin" "$scratch/tmp"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
PATH="$scratch/bin:$PATH" TMPDIR="$scratch/tmp" node "$fx/verify_pinned_modules.mjs" "$archives"
PATH="$scratch/bin:$PATH" TMPDIR="$scratch/tmp" node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/view "$fx/view_tab_focus.mjs" > "$scratch/replay.jsonl"
cmp "$fx/view_tab_focus.jsonl" "$scratch/replay.jsonl"
env -u CARGO_TARGET_DIR CARGO_BUILD_JOBS=3 cargo test --locked --offline \
    -p codemirror-parity-tests --test view_tab_focus
```
