# Basic Setup: explicit completion in a read-only editor

The [oracle](setup_read_only_completion.mjs) records synthetic key-down events in headless Chromium 159.0.8154.6 with `codemirror` 6.0.2, `@codemirror/autocomplete` 6.20.4, `@codemirror/state` 6.7.6, and `@codemirror/view` 6.44.0. The editor contains plain text and has one source with two static suggestions. The oracle waits for the suggestions before sending the navigation and acceptance keys.

`Ctrl+Space` starts an explicit query and `ArrowDown` selects the second option in both editor states. In the read-only state, `Enter` leaves the document, caret, and undo depth unchanged. `Escape` closes the suggestions. In the writable control, `Enter` inserts the second option and adds an undo entry.

The fixture checks key cancellation and editor state only. It does not test native event delivery, OS shortcuts, popup appearance, or behavior without a registered source.

## Replay

Run from the repository root with the cached Chromium and npm archives. The fallback downloader is blocked, npm is offline, and the browser runner uses headless mode without a Wayland flag.

```sh
set -eu
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf 'WSL detected: '; uname -r
fi
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fx=crates/parity-tests/tests/fixtures
scratch=$(mktemp -d "$HOME/.cache/codemirror-setup-read-only-replay.XXXXXX")
mkdir "$scratch/bin" "$scratch/tmp"
printf '%s\n' '#!/bin/sh' 'echo "offline replay: curl blocked" >&2' 'exit 1' > "$scratch/bin/curl"
chmod +x "$scratch/bin/curl"
export PATH="$scratch/bin:$PATH" TMPDIR="$scratch/tmp" npm_config_offline=true
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" codemirror \
    "$fx/setup_read_only_completion.mjs" > "$scratch/replay.jsonl"
cmp "$fx/setup_read_only_completion.jsonl" "$scratch/replay.jsonl"
env -u CARGO_TARGET_DIR CARGO_BUILD_JOBS=3 cargo test --locked --offline \
    -p codemirror-parity-tests --test setup_read_only_completion --test setup_keymap --test setup_commit_characters
```

For a baseline check, copy only `tests/setup_read_only_completion.rs` and `tests/fixtures/setup_read_only_completion.jsonl` into `crates/parity-tests/` in a pre-fix workspace snapshot. Use a separate Cargo target and temporary directory under `$HOME/.cache`. Run the same Cargo command with only `--test setup_read_only_completion`. The pre-fix code leaves read-only `Ctrl+Space` unhandled and the completion session inactive.
