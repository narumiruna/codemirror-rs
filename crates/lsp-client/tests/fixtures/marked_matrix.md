# Stock Markdown differential: LSP client 6.3.1

`src/text.ts` in the LSP archive uses Marked 15.0.12 with default GFM rules, a code-token visitor and synchronous parsing. The plugin calls `sanitizeHTML` on the completed result, not on each token. The reference is the pinned package, not a CommonMark HTML writer or a DOM serialization.

| Inputs | Count | What is compared |
| --- | ---: | --- |
| Focused cases | 34 | Quotes, lists, raw HTML blocks and inline tag state, reference keys and precedence, emphasis masking, GFM URLs, code spans, fences, ragged tables, invalid URIs, entities and UTF-16 units. Includes a discarded list token that still affects later inline lexing. |
| Cross product | 144 | Six container prefixes × four continuations × six inline bodies. Every definition follows the container. |
| CommonMark examples | 652 | Every `spec_test_*` input in the local `pulldown-cmark` 0.13.6 crate. The expected output comes from Marked, **not** from the CommonMark suite. |
| GFM examples | 14 | All nine GFM table, three strikethrough and two task-list examples in that same archive. |

For each of the 844 rows in `marked_matrix.jsonl`:

1. `marked_matrix.mjs` records HTML plus the complete ordered sequence of code language and text pairs. An indented block has no language; an unnamed fence has an empty string.
2. `stock_marked_corpus_matches_html_and_code_token_visits` compares UTF-16 buffers without replacing invalid units. Its callback declines each code block. Separate mounted-plugin rows test successful highlighting, current-language fallback, multiline `<br>` output and sanitizer replacement.
3. In the packaged replay, `marked_browser.mjs` builds a mounted Chromium oracle from the shipped fixture. It calls the actual `LSPPlugin.docToHTML` on every input. It checks the HTML passed to the sanitizer, exactly one call, its replacement result and the language callback order. It never inserts the generated fragment into the DOM. The packaged Rust consumer also runs with an empty executable search path and a one-process limit.

## Regenerate offline

Use the local npm archive root and the Cargo cache file pinned in `Cargo.lock`. Both generators check the archive digest before loading data. Node and `tar` are test tools, not Rust runtime dependencies.

```sh
fixtures=crates/lsp-client/tests/fixtures
node "$fixtures/marked_matrix.mjs" "$ARCHIVES" "$PULLDOWN_CRATE" > "$SCRATCH/matrix.jsonl"
cmp "$SCRATCH/matrix.jsonl" "$fixtures/marked_matrix.jsonl"
node "$fixtures/marked_rules.mjs" "$ARCHIVES" > "$SCRATCH/rules.rs"
rustfmt --edition 2024 "$SCRATCH/rules.rs"
cmp "$SCRATCH/rules.rs" crates/lsp-client/src/lsp/documentation/marked/rules.rs
```

The published Marked npm archive does not contain its test suite. The `spec_test_*` inputs come from the [CommonMark specification](https://spec.commonmark.org/) by John MacFarlane and contributors. The `gfm_*` inputs come from the [GitHub Flavored Markdown specification](https://github.github.com/gfm/) by GitHub and contributors. These specification examples are distributed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). The JSONL changes their container format and pairs them with output from the pinned renderer. The grammar notices are in the component `LICENSE`.

See [the plugin contract](public_plugin.md) for resource limits and the distinction between HTML data and inert native layout. See [the packaged replay](../../../parity-tests/host-probes/x11/lsp-package/README.md) for the export, peer and real-window checks.
