# Legacy Groovy delimiter indentation

The stock Groovy mode in `@codemirror/legacy-modes` 6.5.5 measures aligned
delimiter columns in UTF-16 code units. Tabs advance to the next tab stop.
A supplementary character can move an opener by one column or by a full tab
stop. An unaligned closer uses the opening line's indentation. A continuation
inside an unaligned delimiter adds the indent unit to that indentation.
Rust edit offsets remain UTF-8 byte offsets.

The fixture compares line indentation for parentheses, brackets, and braces,
including closing delimiters. It covers LF, CRLF, tab stops, and an edit from
`β` to `🧪` and back. The samples are editor text, not executed Groovy.
The replay uses CodeMirror's state and language APIs in Node.js. It does not
check a browser view, token styles, or other legacy modes.

Run from the repository root with Node.js that supports
`node:module.findPackageJSON` and Linux user and network namespaces.

```sh
set -eu
lane=$(mktemp -d "$HOME/.cache/codemirror-groovy-indent.XXXXXXXX")
mkdir "$lane/bin" "$lane/tmp"
for tool in curl wget; do
    printf '%s\n' '#!/bin/sh' 'echo "offline replay: download denied" >&2' 'exit 97' > "$lane/bin/$tool"
    chmod +x "$lane/bin/$tool"
done
export PATH="$lane/bin:$PATH" TMPDIR="$lane/tmp" npm_config_offline=true
unset CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR CARGO_BUILD_BUILD_DIR
export CARGO_BUILD_JOBS=3

archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
fixture=crates/legacy-modes/tests/fixtures/groovy_delimiter_indent
unshare -Urn node crates/parity-tests/tests/fixtures/verify_pinned_modules.mjs "$archives"
unshare -Urn node "$fixture.mjs" "$archives" > "$lane/replay.jsonl"
cmp "$fixture.jsonl" "$lane/replay.jsonl"
cargo test --locked --offline -p codemirror-legacy-modes --test groovy_delimiter_indent
```
