# codemirror-rs

`codemirror-rs` is a partial Rust port of CodeMirror 6. It provides editor state, transactions, history, commands, and language services. It does not require GPUI or a browser.

- [Crate guide](crates/codemirror/README.md)
- [CodeMirror 6 migration coverage](docs/codemirror-migration-coverage.md)
- [Upstream package pins](docs/codemirror-upstream.json) and [license notices](docs/licenses/)

Add `codemirror-rs` for the complete editor, or depend directly on a smaller crate such as `codemirror-state` or `codemirror-stream-parser`. See the [workspace and API guide](crates/codemirror/README.md#workspace) for package boundaries and import changes.

From the repository root, run:

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
prek run --all-files
```

The Rust tests use fixtures stored in this repository. The [crate guide](crates/codemirror/README.md#codemirror-6-reference) describes how to verify the upstream references.

Changenote tracks one release for the workspace. Record changes to any library crate under `codemirror-rs`. Changenote updates the version in `crates/codemirror/Cargo.toml`. Update other crate versions separately when needed.

Configure [Trusted Publishing](https://crates.io/docs/trusted-publishing) on crates.io for each publishable crate. Set the repository owner to `narumiruna`, the repository name to `codemirror-rs`, and the workflow filename to `release.yml`. Leave the environment blank. Crates.io requires an API token for the first publication of each new crate. Publish these first versions outside the workflow, in dependency order. Do not store the API token in GitHub.

The Release workflow publishes after a Changenote release pull request merges into `main`. To publish versions that are already on `main` after you set up Trusted Publishing, run the Release workflow on `main` with `publish` enabled. The workflow skips `codemirror-parity-tests` and versions already on crates.io. If crates.io limits the publish rate, wait until the specified retry time, then rerun the job.
