# Host-authorized LSP navigation

In `@codemirror/lsp-client` 6.3.1, a jump uses only the first location in a reply. For a different URI, it waits for the workspace's `displayFile` hook. If the hook returns an editor for a file that was not open at request time, the client reads the position from that editor's current document. If the hook declines, the client does not try another location.

The native `resolve_jump_for_display` method keeps that first location for the host to inspect. The host must authorize the URI and supply a live editor before it calls `NavigationJump::transaction`. The transaction checks both UTF-16 endpoints against the supplied editor for a newly displayed target. For a target that was open at request time, it still checks the original attachment and maps the range through accepted edits. The source must remain current in both cases. The planner does not open a URI, move focus, or edit a document. The existing `resolve_jump` method still limits jumps to targets open at request time.

## Capture and replay

From the repository root, set `ARCHIVES` to the npm archive tree and `HEADLESS_CHROME` to the browser executable. The capture runner checks the package archives against the manifest pins. All editors and server replies are in memory.

```sh
fixture=crates/lsp-client/tests/fixtures/lsp_navigation_display
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs \
  "$ARCHIVES" "$HEADLESS_CHROME" @codemirror/lsp-client "$fixture.mjs" > /tmp/lsp-navigation-display.jsonl
cmp "$fixture.jsonl" /tmp/lsp-navigation-display.jsonl
cargo test --locked -p codemirror-lsp-client --test navigation_display
```

The replay checks all four jump request methods, a detached editor, an editor attached after the reply, a draft updated before the display hook completes, a declined first location followed by a valid second one, and empty and null replies. It checks the byte selection and scroll request without an edit. Native guard tests separately check invalid positions and stale attachments. This does not test a host file loader or an external language server.
