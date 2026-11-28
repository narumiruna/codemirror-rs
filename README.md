# codemirror-rs

`codemirror-rs` is a partial Rust port of CodeMirror 6. It provides editor state, transactions, history, commands, and language services. It does not require GPUI or a browser.

- [Crate guide](crates/codemirror/README.md)
- [CodeMirror 6 migration coverage](docs/codemirror-migration-coverage.md)
- [Upstream package pins](docs/codemirror-upstream.json) and [license notices](docs/licenses/)

The Cargo package is `codemirror-rs`. Its Rust library name remains `gpui_editor_codemirror` for compatibility with GPUI Editor.

From the repository root, run:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
prek run --all-files
```

The Rust tests use fixtures stored in this repository. The [crate guide](crates/codemirror/README.md#codemirror-6-reference) describes how to verify the upstream references.
