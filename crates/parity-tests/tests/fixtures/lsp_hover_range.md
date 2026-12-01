# Optional LSP hover range

In `@codemirror/lsp-client` 6.3.1, an omitted or null `range` anchors a hover tooltip at the requested position. An explicit range anchors it at the supplied endpoints. A null result produces no tooltip. The fixture uses an astral character before the hover position to check conversion from UTF-16 columns to UTF-8 byte offsets. The Rust adapter still rejects malformed non-null ranges.

## Replay

Run from the repository root. Use an installed Chromium headless shell that supports `--ozone-platform=headless`. The network namespace permits loopback only for the fixture files. The LSP peer responds in memory. No language server runs.

```bash
set -euo pipefail
lane=$(mktemp -d "$HOME/.cache/codemirror-lsp-hover-range.XXXXXX")
mkdir -p "$lane"/{tmp,deny}
export TMPDIR="$lane/tmp" PATH="$lane/deny:$PATH" CARGO_BUILD_JOBS=3
export npm_config_offline=true PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1
unset CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR
for tool in curl wget; do
    printf '#!/bin/sh\necho "download blocked" >&2\nexit 97\n' > "$lane/deny/$tool"
    chmod +x "$lane/deny/$tool"
done
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    printf 'WSL detected; using headless Chromium without Wayland\n'
fi
printf '%s\n' '#!/bin/sh' \
    'exec "$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell" --no-sandbox --ozone-platform=headless "$@"' \
    > "$lane/chromium-headless"
chmod +x "$lane/chromium-headless"
fixtures=crates/parity-tests/tests/fixtures
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
unshare -Urn node "$fixtures/verify_pinned_modules.mjs" "$archives"
unshare -Urn sh -ec 'ip link set lo up; exec "$@"' sh \
    node "$fixtures/capture_browser_fixture.mjs" "$archives" "$lane/chromium-headless" \
    @codemirror/lsp-client "$fixtures/lsp_hover_range.mjs" > "$lane/replay.jsonl"
cmp "$lane/replay.jsonl" "$fixtures/lsp_hover_range.jsonl"
unshare -Urn cargo test --locked --offline -p codemirror-parity-tests --test lsp_hover_range
```

The replay checks request parameters and tooltip positions, not geometry, Markdown rendering, or browser input events.
