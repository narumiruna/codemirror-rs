# Scroll-past-end installation lifecycle

`view_scroll_past_end.jsonl` records nine snapshots from headless Chromium 159.0.8154.6 with `@codemirror/view` 6.44.0 and `@codemirror/state` 6.7.6. The browser measures a fixed scroller and reads the applied `padding-bottom`. A short viewport keeps the previous value while the extension remains installed. Removal followed by reinstallation resets the pad to 1,000 px, even when the native host does not read padding at the disabled step (`read: false`). Duplicate extension values in one continuous installation do not reset it. The fixture also checks that the CRLF and Unicode source is unchanged.

The native host supplies viewport height, default line height, and top padding. It owns padding application and uses a fresh `EndScrollPadding` when replacing the view. This checks the lifecycle and measurements, not native painting or scroll events.

Replay from the repository root. This uses only local archives, aborts if any archive is missing, and verifies them against the manifest. The browser capture runner uses headless mode without Wayland flags, including on WSL.

```sh
set -eu
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
printf 'WSL_DISTRO_NAME=%s WSL_INTEROP=%s\n' "${WSL_DISTRO_NAME:-}" "${WSL_INTEROP:-}"
uname -r
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
for archive in @codemirror__view/view-6.44.0 @codemirror__state/state-6.7.6 \
    @marijn__find-cluster-break/find-cluster-break-1.0.4 style-mod/style-mod-4.1.5 \
    w3c-keyname/w3c-keyname-2.2.8 crelt/crelt-1.0.7; do
    test -r "$archives/$archive.tgz"
done
PATH="$scratch/bin:$PATH" node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/view "$fx/view_scroll_past_end.mjs" > "$scratch/replay.jsonl"
cmp "$fx/view_scroll_past_end.jsonl" "$scratch/replay.jsonl"
CARGO_BUILD_JOBS=3 CARGO_TARGET_DIR="$PWD/target" cargo test --locked --offline \
    -p codemirror-parity-tests --test view_scroll --test view_scroll_handlers --test view_scroll_snapshot
```
