# `@codemirror/lang-json` 6.0.2: package audit

The [export inventory](../../../../docs/codemirror-upstream-exports.json) lists `json`, `jsonLanguage`, and `jsonParseLinter`. The [package replay](json_physical.mjs) checks those exports against the installed archives, not a replacement grammar. Parser pins are `@lezer/json` 1.0.3, `@lezer/lr` 1.4.13, and `@lezer/common` 1.5.7. Service pins include `@codemirror/language` 6.13.1, `@codemirror/state` 6.7.6, `@codemirror/lang-markdown` 6.5.2, and `@codemirror/lint` 6.9.8.

| Export | Native entry and evidence |
| --- | --- |
| `json` | `language::json::json_extension_utf16()` installs the stock lossless language and its view worker. Fresh factory calls use the same parser, clock and worker binding. No lint source, input handler or bracket matcher is installed. `json_extension()` is the synchronous byte adapter. The lossless direct, cold and round-budget constructors remain separate. See `json_stock_factory`, `json_language_handle` and `json_utf16_state`. |
| `jsonLanguage` | `json_language()` supplies the parser, configured node types, data facet, fold and indent rules, bracket roles, bidirectional text isolation, and highlights. `json_raw_metadata`, `json_utf16_parse`, `json_unit_indent_fallback`, `json_fold_query`, and `json_default_bracket_roles` distinguish grammar properties from editor services. `markdown_unit_json_fence` checks absolute errors and retained service snapshots across parser replacement. |
| `jsonParseLinter` | `json_parse_linter_utf16()` returns the raw signed point and exact message units, or reports a source error. The [V8 matrix](../../../parity-tests/tests/fixtures/json_utf16_lint_matrix.mjs) checks 13,564 observations. `json_parse_lint_source_utf16()` installs separately through `linter`. `json_utf16_lint_source` replays the installed worker, mapped points, failed scans, panel text, and clear-on-repair against real Chromium. |

## Physical objects and publication

A fresh unit job opts into physical publication with `use_fragments` (pass an empty set to collect the initial donor). Stock unit attachments and staged Markdown JSON do this automatically. `json_physical` compares the named tree, recovery positions, anonymous Tree boundaries, packed buffer words, lookahead and object identity against **each** donor. A range match alone is not evidence of reuse. The final ranged parse contains exclusive objects from at least three earlier publications. The test also covers:

- Edit mapping across excluded UTF-16 units and quoted Markdown prefixes; independent edits from the same donor; rejection of a different grammar or a changed selected unit.
- Stock eligibility on the **new** input. `json_unit_buffer_boundary`, `json_multi_fragment`, and `json_unit_fragment_frontier` cover open edges, packed children and the 4,096-unit boundary.
- A strict job with an explicit unchanged, previously repaired donor. The pinned LR parser does not inspect a shifted object's descendants. A changed node type blocks that candidate; shared descendants keep their original properties. Live strict errors, edits into a repair, and strict Markdown work beyond the initial viewport still report absolute offsets.
- A scroll before an edit, pending and privately completed work, filtered publication, a selection-only update and retained snapshots. Pending work can set the next target but not invent donors. Privately completed work does not change syntax on the old state. An ordinary accepted transaction can adopt it, even when its explicit publication effect was filtered out.

## Deep packed coordinates

The [packed-word oracle](json_flat_words.mjs) compares the public direct parser and installed state at depths 2,502 and 2,503. It checks strings of 65,535, 65,536 and 65,537 units, two lookahead gaps, and a shifted word that wraps to a grammar term. The [Rust replay](../json_flat_words.rs) checks all physical words, every named visit up to the first missing row, lookups and shared objects before and after an insertion. At width 65,536 the stock packed string has range `2503..2503`; at 65,537 it has range `2503..2504`. Those are the pin's coordinates, not the original token span.

Use a unit parse job with `use_fragments` for direct stock parsing and `SyntaxTree::try_visit` for fallible named traversal. An unrecognized packed type stops the visitor at the same point as the reference and returns its term and range rather than panicking. The stock editor attachment reads the same physical words. The separate synchronous checked API keeps source geometry for callers that need it. The [checked-coordinate replay](../../../parity-tests/tests/json_cold_geometry.rs) verifies that distinction.

## Stock clock and private parse state

The factory uses a monotonic millisecond clock. `timed_viewport_extension_utf16(now_ms)` runs the same code with a supplied clock. Installation targets at most 3,000 units. Installation and edits expire **strictly past** 20 ms, not at equality. A token may cross `stopAt` in one advance. If the clock expires before closure, coverage is the observed parser position, not necessarily the target or the returned tree end. The [crossing-token replay](json_physical.mjs) distinguishes 3,000 from 3,603 for the same input.

The [private-state replay](json_timed_private.mjs) uses the real package state, configured parser and `ParseContext`. The native [transaction tests](../json_timed_private.rs) drop the first caller after 40 rounds and continue with a different caller. They compare the remaining round count, coverage, tree end and every named term and range by checksum. Raising a pending stop from 60 to 120 does not move it forward. In the same work call, the pin finishes the short tree and then restarts without a stop; the result covers all 4,556 units. A pending edit copies donors before closing the old parse. A later transaction from that old state can adopt the closed tree. Neither the edit nor a filtered publication changes the old state's public syntax.

Strict tests cover a successful stopped tree, an error reached only on restart, and a failed edit. Once the strict parser faults at unit 3,401, closing the old job can reject even a repair. A separate case fails at unit 7 *during* that close. Retrying cannot publish a fallback tree. The shared timed worker drives the JSON unit job, including its `JsonRecovering` profile, configured node rows and verified physical fragments. `json_physical` replays the same scroll, edit and publication sequence for timed and round attachments and checks object identity against every donor.

The [27-row worker replay](json_timed_host.jsonl) covers a 3,000 ms pool in a 30-second window, accepted and filtered input, a blocked parser replacement, detach, renewal and input interruption. A completed worker does not queue new work just because the parser changes: with a new prefix of 3,000 it stays idle at viewport end 64 but queues at 4,556. The [Chromium control](json_timed_browser.mjs) uses real layout, platform idle callbacks and a mounted `EditorView`. A queued wake follows the replacement parser, publishes the fold, and leaves both earlier trees intact. A separate lint dispatch preserves diagnostic message units, including an isolated surrogate. After removal an old native ticket does not sample the clock and its publication cannot enter a new stock context.

`json_unit_schedule` also checks real Chromium viewport targets through EOF on a large edited recovery document. The repeat capture matched all 22 steps, tree ends, coverage values and publications. Four observations had viewport start 285196 rather than 282646; neither the viewport end nor the parse target changed. These tests compare work decisions and observable results, not the speed of two runtimes.

## Boundaries

The native parser still enforces work, depth, and optional fragment-retention limits. When optional evidence is unavailable it does not assume physical identity. The byte-offset APIs and synchronous incremental parser are native convenience paths; neither claims general JavaScript physical identity. A checked byte range cannot split a scalar. Host wake delivery and rendering belong to the host, not this language package.

The [signed diagnostic capture](../../../parity-tests/tests/fixtures/json_lint_signed.mjs) uses Chrome for Testing 159.0.8154.6 with a real `EditorView`. For `?at line 1 column 0`, both raw linters return `-1`. The installed browser lint package counts one diagnostic and iterates no ranges. The lossless batch keeps the signed source point; checked conversion to a document range returns `None`. [The browser mutation trace](../../../parity-tests/tests/fixtures/lint_signed_points.mjs) checks the count and iteration separately after edits, replacement, clearing, navigation, filtering and duplicate points. The body and gutter apply separate filters; the gutter rejects a remaining negative line lookup. An invalid source line fails the scan. A Markdown state with a verified JSON fence still passes the whole host document to the JSON lint source. The native byte validator and the separate one-point publication API retain their checked positions.

## Package recommendation and verification

**Recommend graduation for all three exports of `@codemirror/lang-json` 6.0.2 on the lossless UTF-16 path.** Use `json_extension_utf16()` for package behavior, not the round-quota adapter. Keep lint opt-in. This recommendation covers JSON, not every host, the legacy byte APIs or other language packages.

The focused Rust runs passed 118 parity tests, 133 language and worker tests, 66 lint tests and 84 syntax tests. Two offline syntax dump tests remained ignored. These are selected suites, not a workspace-wide result. Scoped Clippy checks passed with warnings denied. The three-export replay, private-context rows, strict install/edit corpus, both idle-clock captures and all 13,564 lint-matrix observations matched the offline pin. Chrome for Testing 159.0.8154.6 reproduced the real idle-worker control, installed lint-source trace, signed diagnostic trace and signed-marker mutations.

## Reproduce

From the repository root, run:

```sh
node crates/languages/tests/fixtures/json_physical.mjs target/cm-reference/archives
node crates/languages/tests/fixtures/json_timed_private.mjs target/cm-reference/archives
node --stack-size=8192 crates/languages/tests/fixtures/json_flat_words.mjs target/cm-reference/archives
node crates/languages/tests/fixtures/lezer_idle_clock.mjs target/cm-reference/archives --json
cargo test --locked -p codemirror-languages --test 'json_*' --test lr_timed_host_clock --test 'wast_xml_timed*'
cargo test --locked -p codemirror-parity-tests --test 'json_*' --test lint_signed_points --test 'markdown*json*' --test 'yaml*json*' --test '*html_json*'
p=crates/parity-tests/tests/fixtures
node "$p/json_utf16_lint_matrix.mjs" target/cm-reference/archives
node "$p/capture_browser_fixture.mjs" target/cm-reference/archives "$CHROME" @codemirror/lang-json,@codemirror/lint crates/languages/tests/fixtures/json_timed_browser.mjs "$p/capture_static_browser_driver.mjs"
node "$p/capture_browser_fixture.mjs" target/cm-reference/archives "$CHROME" @codemirror/lang-json,@codemirror/lint "$p/json_utf16_lint_source.mjs"
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs target/cm-reference/archives "$CHROME" @codemirror/lang-json,@codemirror/lang-markdown,@codemirror/lint crates/parity-tests/tests/fixtures/json_lint_signed.mjs
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs target/cm-reference/archives "$CHROME" @codemirror/lang-json,@codemirror/lint crates/parity-tests/tests/fixtures/lint_signed_points.mjs
```
