# Snippet zero tab-stop rank

The pinned `@codemirror/autocomplete` 6.20.4 build gives `${0}` and `#{0}` numeric rank `1,000,000,000`. This makes zero the final stop after ordinary numbered fields if there are no unnumbered fields. It comes before unnumbered fields and numbers greater than `1,000,000,000`. An explicit field with rank `1,000,000,000` is linked to zero; each occurrence keeps its own default text.

The three rows in `snippet_zero_rank.jsonl` record the inserted text, selections in UTF-8 bytes, forward and backward navigation, and whether navigation requests scrolling. The oracle uses the published snippet API with `EditorState` and a dispatch callback. It does not create an `EditorView`, send keyboard events, or check rendering. This replay does not cover escaped-field offsets or JavaScript number rounding outside the safe integer range.

## Replay

Run from the repository root. The download stubs fail if a pinned archive is missing. The Cargo test uses the repository's default target directory.

```sh
set -eu
scratch=$(mktemp -d "$HOME/.cache/codemirror-snippet-zero-rank.XXXXXXXX")
mkdir "$scratch/bin" "$scratch/tmp"
for tool in curl wget; do
    printf '%s\n' '#!/bin/sh' 'echo "offline replay: download denied" >&2' 'exit 1' > "$scratch/bin/$tool"
    chmod +x "$scratch/bin/$tool"
done
export PATH="$scratch/bin:$PATH" TMPDIR="$scratch/tmp" npm_config_offline=true CARGO_BUILD_JOBS=3
unset CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR CARGO_BUILD_BUILD_DIR
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
fx=crates/parity-tests/tests/fixtures
node "$fx/verify_pinned_modules.mjs" "$archives"
node "$fx/snippet_zero_rank.mjs" "$archives" > "$scratch/replay.jsonl"
cmp "$fx/snippet_zero_rank.jsonl" "$scratch/replay.jsonl"
cargo test --locked --offline -p codemirror-parity-tests --test snippet_zero_rank
```

To check the old behavior, copy only `crates/parity-tests/tests/snippet_zero_rank.rs` and `crates/parity-tests/tests/fixtures/snippet_zero_rank.jsonl` to the corresponding paths in a pre-fix workspace snapshot under `$HOME/.cache`. From that snapshot, run the same Cargo test with a separate `CARGO_TARGET_DIR` and `TMPDIR` under `$HOME/.cache`. Expect the ordinary numeric case to pass and the other two cases to fail at their first forward navigation step.
