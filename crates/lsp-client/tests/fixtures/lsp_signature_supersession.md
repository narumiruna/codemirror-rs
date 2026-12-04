# Signature request supersession

In the pinned `@codemirror/lsp-client` 6.3.1, starting a signature request does not close the current tooltip or send `$/cancelRequest`. It makes older pending replies in that editor inert. A typed retrigger supersedes an explicit request without setting a selection. A newer explicit request also supersedes a request at the same caret. An older null reply cannot clear the tooltip; a late positive reply cannot reopen it after the latest null reply. A pending request in another editor still resolves.

The native replay uses `LspSession` for the recorded request IDs and replies. It compares JSON-RPC objects and each editor's visible label and byte anchor. The emoji in the document checks that wire positions still count UTF-16 units. The typing step checks that `didChange` precedes the retrigger. The native API marks older replies stale after successful preparation for an attached editor; the host still owns admission and cancellation. Unattached requests remain independent.

From the repository root, set `ARCHIVES` to the local pin archive directory and `HEADLESS_CHROME` to the browser executable. The capture tool verifies the SHA-512 pins before loading the packages. The page and npm modules are served on loopback; LSP replies come from an in-memory peer only.

```sh
fixture=crates/lsp-client/tests/fixtures/lsp_signature_supersession
replay=$(mktemp)
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs \
  "$ARCHIVES" "$HEADLESS_CHROME" @codemirror/lsp-client "$fixture.mjs" > "$replay"
cmp "$replay" "$fixture.jsonl"
CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false \
  cargo test --locked --offline -p codemirror-lsp-client --test signature_supersession
```
