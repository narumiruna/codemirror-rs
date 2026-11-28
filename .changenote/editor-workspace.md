---
codemirror-rs: minor
codemirror-autocomplete: patch
codemirror-collab: patch
codemirror-commands: patch
codemirror-history: patch
codemirror-language: patch
codemirror-language-data: patch
codemirror-languages: patch
codemirror-legacy-modes: patch
codemirror-lint: patch
codemirror-lsp-client: patch
codemirror-merge: patch
codemirror-search: patch
codemirror-state: patch
codemirror-stream-parser: patch
codemirror-syntax: patch
codemirror-theme-one-dark: patch
codemirror-view: patch
$type: changed
---

Split the editor into Rust crates for state, syntax, view, editor features, and bundled languages. Keep `codemirror-rs` as the full editor entry point. Import the language query traits for viewport and catalog methods, and use typed language IDs for highlight scopes.
