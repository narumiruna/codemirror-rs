# codemirror-rs

`codemirror-rs` is a partial Rust port of CodeMirror 6. It provides editor state, transactions, history, commands, and language services. It does not require GPUI or a browser.

- [Crate guide](crates/codemirror/README.md)
- [CodeMirror 6 migration coverage](docs/codemirror-migration-coverage.md)
- [Upstream package pins](docs/codemirror-upstream.json) and [license notices](docs/licenses/)

Add `codemirror-rs` from crates.io for the complete editor. The repository keeps private Cargo crates for development. For example, run `cargo check --locked -p codemirror-state` to check only the state crate. See the [workspace and API guide](crates/codemirror/README.md#workspace) for the component boundaries.

From the repository root, run:

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
prek run --all-files
```

The [Checks workflow](.github/workflows/ci.yml) runs the same Rust tests with `CARGO_PROFILE_TEST_DEBUG=0` and `CARGO_PROFILE_TEST_INCREMENTAL=false` to reduce the disk space that test builds use.

The Rust tests use fixtures stored in this repository. The [crate guide](crates/codemirror/README.md#codemirror-6-reference) describes how to verify the upstream references.

Changenote tracks one release for the workspace. Record changes to any library crate under `codemirror-rs`. Changenote updates the version in `crates/codemirror/Cargo.toml`. The private crates are not published separately.

After Changenote verifies the merge of a version pull request, the [Release workflow](.github/workflows/release.yml) pushes a `v<version>` tag and creates a GitHub Release with notes from `CHANGELOG.md`. It then publishes `codemirror-rs` to crates.io from the same commit. If GitHub publication fails, rerun the failed jobs in the original run before merging another version pull request.

Configure [Trusted Publishing](https://crates.io/docs/trusted-publishing) for `codemirror-rs` on crates.io. Set the repository owner to `narumiruna`, the repository name to `codemirror-rs`, and the workflow filename to `release.yml`. Leave the environment blank. To retry only the crates.io upload for a version already on `main`, run **Release** on `main` with `publish` enabled.

Release assembles a standalone `codemirror-rs` package in a temporary directory. The package includes the private crates as modules and does not depend on child crates from crates.io. If two modules use the same registry dependency with the same settings, the package enables the Cargo features requested by either module. To assemble and verify the archive without uploading it, run:

```sh
uv run --no-project python scripts/package_crate.py package --locked
```
