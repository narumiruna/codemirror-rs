# Go completion audit

The oracle in `go_picker_identity.mjs` checks the four runtime exports of `@codemirror/lang-go` 6.0.1. Run it with the local archive directory as its argument. It assigns IDs to JavaScript objects before it serializes results. The Rust replay, `go_picker_identity.rs`, assigns IDs to live `Arc<PickedCompletion>` allocations in the same query order.

| Export | Public observation |
| --- | --- |
| `goLanguage` | A parser without completion support still supplies syntax to a direct source call. The source reads the accepted tree, not the parser frontier. |
| `go` | The installed sources are fixed first, local second. A fresh provider has a distinct fixed callback and option array. It shares each fixed item and the local callback. |
| `localCompletionSource` | Each result has its own list. Items from a named scope survive while its Tree or its row in the same TreeBuffer survives. Equal names and equal positions do not establish identity. |
| `snippets` | `go::utf16::snippets()` exposes the 15 shared options in export order. The [package consumer](../../../codemirror/tests/go_picker.rs) compares their addresses with the fixed catalog. `go_utf16_completion.rs` accepts all 15 through the shared picker and checks the transaction's item address. |

`@lezer/common` 1.5.7 does not call the `TreeCursor.iterate` enter callback for anonymous Trees, even with `IncludeAnonymous`. Thus the `> 8192` branch in the Go package does not establish a cache entry for a repeat. The oracle checks an edit that reuses large repeat allocations but replaces every option gathered by the file scope. A separate edit retains a packed Block at the same buffer row and a different document offset.

For a position beyond a published prefix, left resolution stays at `SourceFile`. Explicit local completion returns only the file definitions in that tree. The fixed source can still match the document word at the cursor. Private parsing does not change either result; adopting a new publication can. `go_unit_viewport.rs` also tests positions inside a published token that ends beyond the reported parser cutoff.

## Shared pick, publication and host checks

Stock UTF-16 string and snippet actions attach the original source item before filters run. The same `picked_completion()` key returns `&PickedCompletion`; no second key or label comparison is necessary. A custom apply callback owns its transaction metadata. The compatibility function that accepts a borrowed value cannot retain its allocation. Use `apply_shared_completion` when applying an `Arc` outside a picker.

`lezer::published_tree_extension_utf16` registers a caller-owned publication field in parser precedence order. The [package consumer](../../../codemirror/tests/go_picker.rs) reads a number and suppresses a string from that field, drops the publication on edit, rechecks the retained snapshot, and reverses precedence against an installed Go parser. Neither source advances a worker.

The [X11 scene](../../../parity-tests/host-probes/x11/go/) covers a top-level Go editor (`--go`) and a Go body mounted by `yamlFrontmatter` (`--go-mounted`). Both use Basic Setup. Fresh Chromium 159.0.8154.6 captures check typing, selected rows, acceptance and four color samples per frame. The accepted transaction records `zzB=source` or `zzB=mounted-source` only if its item is the source object from the start state. The mounted case also checks the outer syntax. Run `setup/replay.sh` with the same flag in the X11 probe build directory. To exercise the distributed crate, run `uv run python scripts/package_crate.py package --locked --offline --allow-dirty --no-verify`, extract the archive **outside** the workspace, run `cargo test --locked --offline --test go_picker` there, and build the X11 probe with `codemirror-rs` pointing to that extraction.

## Grammar and worker controls

The [handle replay](../../../parity-tests/tests/go_language_handle.rs) checks the package grammar corpus. The [deep call replay](../../../parity-tests/tests/go_deep_calls.rs) checks forked calls to depth 1,024. The [byte](../go_body_byte_edits.rs) and [unit](../go_body_edits.rs) edit replays compare pinned fragment ownership, not only final names. [Private work](../go_private_publication.rs) and [idle clock](../go_cpp_idle_clock.rs) tests distinguish state publication from work completed by a retained worker. Quoted fences and front matter do not require a synchronous parse for a completion query.

`go_recovery_matrix.mjs --skipped-markers` (pass the archive directory before the flag) adds 18 cases to the 1,500 damaged declarations. At EOF a skipped comment can follow a sinking context marker. After a long skipped gap, a named empty reduction can include the preceding lookahead record. The replay checks strict failure offsets and hashes each permissive term, range, depth and buffer flag. An independent audit compared 15 Go 1.27.1 standard library files and their half-file prefixes. For `go/parser/parser.go` (SHA-256 `8cdd62681def6a016c69df417ffd8120eaeab5a4e62ede28b350f47b7381604d`) both strict parsers stop at unit 2921. The permissive parse matches 23,297 named rows and packed-flag hash 801342132. Before the empty-reduction fix the native tree lost 23,161 packed flags.

## Scope
- The Go-specific value adapter and byte `SourceResult` do not expose per-item identity. The byte viewport source requires a published Go document and a UTF-8 character boundary.
- With no published syntax, a direct shared fixed-source call checks only the document prefix. An explicit local query returns an empty list. Arbitrary private data in an unrelated state field is not a published syntax tree.
- A tree with no physical object receipts caches items only for that publication. This audit does not change which fragments the parser accepts or establish identity between independent parses.
- The native LR runtime has work limits. Byte offsets cannot address the interior of a scalar. Manual round budgets and synchronous byte adapters do not simulate browser time.
