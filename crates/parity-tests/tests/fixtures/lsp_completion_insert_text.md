# Empty LSP completion insertion text

The pinned `@codemirror/lsp-client` 6.3.1 picker uses the original display label when the optional `insertText` is empty or absent and there is no explicit edit text. `filterText` only changes the text used to match the input. A nonempty `insertText` still inserts its exact contents, including whitespace. An explicit edit takes precedence. The native planner still treats an explicit empty `textEdit.newText` as a deletion; this is a native guard test, not a stock picker comparison.

## Replay

Run from the repository root. Set `CHROMIUM_HEADLESS_SHELL` to an installed Chromium headless shell path. The fixture server serves only local files. The LSP peer sends its replies in memory.

```bash
set -euo pipefail
lane=$(mktemp -d "$HOME/.cache/codemirror-lsp-insert-text.XXXXXX")
mkdir -p "$lane"/{tmp,deny}
export TMPDIR="$lane/tmp" PATH="$lane/deny:$PATH" CARGO_BUILD_JOBS=3
export CHROMIUM_HEADLESS_SHELL npm_config_offline=true PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1
unset CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR
for tool in curl wget; do
    printf '#!/bin/sh\necho "download blocked" >&2\nexit 97\n' > "$lane/deny/$tool"
    chmod +x "$lane/deny/$tool"
done
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf 'WSL detected; using headless Chromium without Wayland\n'
fi
printf '%s\n' '#!/bin/sh' \
    'exec "${CHROMIUM_HEADLESS_SHELL:?Set the path to Chromium headless shell}" --no-sandbox --ozone-platform=headless "$@"' \
    > "$lane/chromium-headless"
chmod +x "$lane/chromium-headless"
fixtures=crates/parity-tests/tests/fixtures
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
unshare -Urn node "$fixtures/verify_pinned_modules.mjs" "$archives"
unshare -Urn sh -ec 'ip link set lo up; exec "$@"' sh \
    node "$fixtures/capture_browser_fixture.mjs" "$archives" "$lane/chromium-headless" \
    @codemirror/lsp-client "$fixtures/lsp_completion_insert_text.mjs" > "$lane/replay.jsonl"
cmp "$lane/replay.jsonl" "$fixtures/lsp_completion_insert_text.jsonl"
unshare -Urn cargo test --locked --offline -p codemirror-parity-tests --test lsp_completion_insert_text
```

The replay checks the UTF-16 request position and document text after accepting one option. It does not check native picker rendering, request cancellation, or a real server connection.
