# LSP completion commit keys

The pinned `@codemirror/lsp-client` 6.3.1 passes `commitCharacters` from the completion reply to `@codemirror/autocomplete` 6.20.4. It has no `completionItem/resolve` hook. The in-memory server advertises `resolveProvider` and supplies item `data`; a commit still sends no resolve request.

## Capture and replay

```sh
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs \
  "$ARCHIVES" "$HEADLESS_CHROME" @codemirror/lsp-client \
  crates/lsp-client/tests/fixtures/lsp_completion_commit.mjs > /tmp/lsp_completion_commit.jsonl
cmp /tmp/lsp_completion_commit.jsonl crates/lsp-client/tests/fixtures/lsp_completion_commit.jsonl
cargo test --locked -p codemirror-lsp-client --test completion_commit
```

`ARCHIVES` is the npm archive tree used by `pinned_modules.mjs`, which checks the SHA-512 digest against the manifest before it extracts a package. The capture uses a real Chromium `EditorView` and an in-memory peer. It sends a synthetic `keydown` to the active popup and records the draft immediately after the handler. A synthetic key does not produce normal browser text input. Every event remains unconsumed, so the capture separates the completion edit from the subsequent insertion of the typed key.

## Before and after

- The replay checks 17 commit-key cases. It compares the draft for text commits, including retained typing and mapped or skipped side edits. It compares the replacement range and converted template for snippet plans; Chromium also records the expanded draft and first field selection. The key is not part of either native plan.
- Previously, `CompletionList::plan_commit` rejected an item whose insert range differed from the shared filter range. The pin commits `print` over `pr` in `😀pr`, not over the wider `😀pr` item range. Native now uses the shared range in commit plans, whether it comes from the list defaults or the first item. The replay also checks retained typing with a mapped side edit and the same range rule for snippets. Explicit insert and replace plans still use each item's own range.
- A touched filter range must still pass the complete-list reuse checks. Non-commit reuse still requires the item to use the shared range. The caller owns popup state, shortcut and read-only checks, selection, snippet application, and normal key insertion. The replay does not verify a native picker, automatic host input, or an external server.
