# Legacy FCL indentation replay

The stock FCL stream mode in `@codemirror/legacy-modes` 6.5.5 measures an
aligned block opener in UTF-16 code units. Tabs advance to the next tab stop.
Unaligned blocks still use the line's indentation and the indent unit.

The capture passes FCL snippets to CodeMirror as text. It queries the indentation
for each line, then replaces a one-unit character with a two-unit character and
back. Both edited states must agree with a fresh state for the same text.

From the repository root, set `chromium` to an installed `chrome-headless-shell`.
The example uses Chrome for Testing 159.0.8154.6. On WSL, run headless without
Wayland. These commands require Node.js with `node:module.findPackageJSON` and
Linux user and network namespaces.

```sh
set -eu
lane=$(mktemp -d "$HOME/.cache/codemirror-fcl-indent.XXXXXX")
mkdir -p "$lane/bin" "$lane/tmp"
for tool in curl wget; do
    printf '%s\n' '#!/bin/sh' 'echo "offline replay: download denied" >&2' 'exit 97' > "$lane/bin/$tool"
    chmod +x "$lane/bin/$tool"
done
export PATH="$lane/bin:$PATH" TMPDIR="$lane/tmp" npm_config_offline=true

archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chromium="$HOME/.cache/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell"
fixture=crates/legacy-modes/tests/fixtures/fcl_indent_columns

unshare -Urn node crates/parity-tests/tests/fixtures/verify_pinned_modules.mjs "$archives"
if [ -n "${WSL_DISTRO_NAME:-}${WSL_INTEROP:-}" ] || grep -qi microsoft /proc/sys/kernel/osrelease; then
    unset WAYLAND_DISPLAY WAYLAND_SOCKET
fi
unshare --map-current-user -n node "$fixture.mjs" "$archives" "$chromium" > "$lane/replay.jsonl"
cmp "$fixture.jsonl" "$lane/replay.jsonl"
env -u CARGO_TARGET_DIR CARGO_BUILD_JOBS=3 cargo test --locked --offline \
    -p codemirror-legacy-modes --test fcl_indent_columns
```
