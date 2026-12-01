# LSP signature tooltip documentation

The pinned `@codemirror/lsp-client` 6.3.1 signature tooltip omits the documentation block when the field is absent or an empty string. It preserves a nonempty string, including whitespace. A `MarkupContent` object with an empty `value` still supplies a documentation block. The native signature plan represents an omitted block as `None`. This rule does not change parameter documentation or the reply sent back in `activeSignatureHelp`.

The browser fixture sends one `textDocument/signatureHelp` request to an in-memory peer, then cycles through the returned overloads. In the transcript, `null` means no documentation element, and `""` means the element is present but empty. The Rust tests check the same request and documentation data. A native-only test checks that parameter documentation and the retrigger payload stay intact. These tests do not check native rendering or a real server connection.

## Replay the pinned capture and named tests

Run from the repository root. Set `CHROMIUM_HEADLESS_SHELL` to an installed Chromium headless shell executable. The network namespace permits only loopback for the browser fixture.

```bash
set -euo pipefail
lane=$(mktemp -d "$HOME/.cache/codemirror-lsp-signature-docs.XXXXXX")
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
tools=crates/parity-tests/tests/fixtures
fixtures=crates/lsp-client/tests/fixtures
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
unshare -Urn node "$tools/verify_pinned_modules.mjs" "$archives"
unshare -Urn sh -ec 'ip link set lo up; exec "$@"' sh node \
    "$tools/capture_browser_fixture.mjs" "$archives" "$lane/chromium-headless" \
    @codemirror/lsp-client "$fixtures/lsp_signature_documentation.mjs" > "$lane/replay.jsonl"
cmp "$lane/replay.jsonl" "$fixtures/lsp_signature_documentation.jsonl"
unshare -Urn cargo test --locked --offline -p codemirror-lsp-client --test signature_documentation
```
