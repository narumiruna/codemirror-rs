---
codemirror-rs: minor
$type: changed
---

Split the editor into Rust crates for state, syntax, view, editor features, and bundled languages. Keep `codemirror-rs` as the full editor entry point. Import the language query traits for viewport and catalog methods, and use typed language IDs for highlight scopes.
