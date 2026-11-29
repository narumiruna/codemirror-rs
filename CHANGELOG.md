## 0.1.5

### Patch Changes

- Publish codemirror-rs as one standalone package. Keep the components as private workspace crates for development.

## 0.1.4

### Patch Changes

- Publish codemirror-rs to crates.io automatically after Changenote verifies the merge of a version pull request.

## 0.1.3

### Patch Changes

- Publish codemirror-rs on demand from the Release workflow. Continue to prepare version pull requests with Changenote.

## 0.1.2

### Patch Changes

- Use crates.io Trusted Publishing for releases without a stored API token.

## 0.1.1

### Patch Changes

- Publish the workspace crates to crates.io when a Changenote release pull request merges.

## 0.1.0

### Minor Changes

- Split the editor into Rust crates for state, syntax, view, editor features, and bundled languages. Keep `codemirror-rs` as the full editor entry point. Import the language query traits for viewport and catalog methods, and use typed language IDs for highlight scopes.

- Rename the Rust library from `gpui_editor_codemirror` to `codemirror_rs`. Update Rust imports or use a dependency alias to keep the previous name. The crates.io package name stays `codemirror-rs`.

## 0.0.1

### Patch Changes

- Enable publishing of the codemirror-rs crate to crates.io and include its license notices in the package. Fix Clippy warnings on Rust 1.99 and 1.100.

