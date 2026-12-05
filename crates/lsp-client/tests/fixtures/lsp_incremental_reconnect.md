# Incremental reconnect replay

In `@codemirror/lsp-client` 6.3.1, a flush during initialization advances the local snapshot immediately. It prepares the change with the **previous** session's sync mode, or as full text on first connect. The new peer receives only `initialize` until it answers. With change notifications enabled, it then receives `initialized`, the original `didOpen` snapshot at version 0, and the already prepared version 1 `didChange`. Later flushes use the new mode.

The replay starts with an emoji and ASCII padding. The emoji uses two UTF-16 units but four UTF-8 bytes. At 1024 UTF-16 units, incremental reconnect sends `Y` at characters 2–3 and then `Z` at characters 3–4, at versions 1 and 2. At 1023 units both edits send full text. A cold start and a full-to-incremental transition send full text for version 1 and a range for version 2. An incremental-to-full transition does the reverse.

The capture uses the pinned editor state and LSP plugin with an in-memory peer. It loads only verified local npm archives and records their versions and SHA-512 pins. Rust checks those pins against the repository manifest and compares the complete JSON-RPC objects through `didClose`. It supplies the captured `initialize` parameters and binds each recorded reply to the new session's request ID; it does not test native defaults for those parameters. The abort test is native-only: it verifies that disconnect discards queued traffic and invalidates mappings, but preserves the synchronized snapshot, pending edits, and last accepted mode. It does not model the JavaScript client's handling of rejected promises.

From the repository root, use a current Node.js with `node:module.findPackageJSON` and the local verified archive directory. The capture expects `/usr/bin/tar` and `/usr/bin/gzip`. If an archive is missing, the capture fails without downloading it.

```sh
fixture=crates/lsp-client/tests/fixtures/lsp_incremental_reconnect
replay=$(mktemp)
node "$fixture.mjs" "$ARCHIVES" > "$replay" && cmp "$replay" "$fixture.jsonl"
rm -f "$replay"
cargo test --locked --offline -p codemirror-lsp-client --test incremental_reconnect
```
