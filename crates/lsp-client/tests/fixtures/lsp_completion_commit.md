# LSP completion commit keys

The pinned `@codemirror/lsp-client` 6.3.1 passes `commitCharacters` from the completion reply to `@codemirror/autocomplete` 6.20.4. It has no `completionItem/resolve` hook. The in-memory server advertises `resolveProvider` and supplies item `data`; a commit still sends no resolve request.

## Capture and replay

```sh
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs \
  "$ARCHIVES" "$HEADLESS_CHROME" @codemirror/lsp-client \
  crates/lsp-client/tests/fixtures/lsp_completion_commit.mjs
cargo test --locked -p codemirror-lsp-client --test completion_commit
```

`ARCHIVES` is the npm archive tree used by the pinned fixture runner. The capture uses a real Chromium `EditorView` and an in-memory server. It sends a synthetic `keydown` to the active popup and records the draft immediately after the handler. A synthetic key does not produce normal browser text input. Every event remains unconsumed, so the capture separates the completion edit from the subsequent insertion of the typed key.

## Before and after

- Before this change, the native LSP list exposed commit character metadata but had no commit planner. An explicit edit was available only if the host chose to apply it. The new replay could not call a native commit hook. With a temporary no-action hook to model that behavior, the `inherited` case reported no commit (`// old\n😀pr`), where Chromium committed (`// old\n😀print`).
- With `CompletionList::plan_commit`, native replay matches the pinned decision for all 13 captured keys. It compares the draft for text commits, including retained typing and mapped or skipped side edits. It checks the replacement range and converted template for the snippet; Chromium also records the expanded draft and first field selection. The key is not part of either native plan.
- The caller still owns popup state, shortcut and read-only checks, selection, snippet application, and normal key insertion. For safety, native commit planning rejects an item with an insert range different from the shared filter range. A touched filter range must pass the existing complete-list reuse checks. The replay does not verify a native picker, automatic host input, or an external server.
