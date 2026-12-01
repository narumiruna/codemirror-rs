# LSP document lifecycle during initialization

The stock `@codemirror/lsp-client` 6.3.1 queues document opens when the connection starts. While it waits for the first `initialize` reply, explicit syncs queue full-text snapshots in order with opens and closes. No document notifications reach the peer before `initialized`. The fixture holds the reply in memory and checks the exact order across two explicit syncs, a close and reopen of the same URI, and an open and close of a temporary editor. It also checks that a later edit to the long document uses the negotiated incremental mode and advances its version again.

## Replay

From the repository root, use a local Chromium headless shell and the local npm archives. The fixture runner verifies each extracted package's SHA-512 against `docs/codemirror-upstream.json`, including transitive dependencies. The stubs below make missing archives fail instead of downloading them. The browser runner serves only loopback files. It does not pass Wayland flags.

```sh
lane=$(mktemp -d "$HOME/.cache/codemirror-lsp-init-replay.XXXXXX")
mkdir "$lane/no-download"
for tool in curl wget; do
    printf '#!/bin/sh\necho "download blocked" >&2\nexit 97\n' > "$lane/no-download/$tool"
    chmod +x "$lane/no-download/$tool"
done
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf 'WSL detected; use headless Chromium without Wayland\n'
fi
chrome="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fixtures=crates/parity-tests/tests/fixtures
PATH="$lane/no-download:$PATH" TMPDIR="$lane" npm_config_offline=true \
    node "$fixtures/capture_browser_fixture.mjs" \
    /tmp/codemirror-rs-goal-checks/offline-pins/archives "$chrome" \
    @codemirror/lsp-client "$fixtures/lsp_initialization_lifecycle.mjs" > "$lane/replay.jsonl"
cmp "$lane/replay.jsonl" "$fixtures/lsp_initialization_lifecycle.jsonl"

env -u CARGO_TARGET_DIR -u CARGO_BUILD_TARGET_DIR CARGO_BUILD_JOBS=3 \
    cargo test --locked --offline -p codemirror-parity-tests --test lsp_initialization_lifecycle
```

Hosts call `LspClient::connecting` when they queue `initialize`. While initializing, `flush` queues full-text snapshots but returns no notifications. Hosts call `connected` after they queue `initialized`, or `disconnected` on failure. A new session opens from the retained snapshots; unsynchronized edits remain pending. The stock replay covers the first connection. On a reconnect, the native client still uses full text until it has capabilities for the new session. The native tests use an in-memory `LspSession`. They do not exercise subprocess I/O or apply server edits. The managed stdio client still accepts flushes only when ready. The fixture omits `initialize.params` because native hosts supply their own initialization parameters.
