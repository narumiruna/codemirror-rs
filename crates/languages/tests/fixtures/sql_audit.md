# SQL 6.10.0 package audit

**Verdict: promote `@codemirror/lang-sql` 6.10.0 for the audited native UTF-16 contract.** All 12 runtime exports have native checks. The installed bundle accepts exact-unit custom dialects and schema keys, including isolated surrogates. The original schema key regression returns `id`. No known SQL-specific difference remains in these replays. This verdict does not extend to arbitrary JavaScript objects, callbacks, or host timing.

`sql_repeat_ranges.mjs` checks the full export list against the archive. The native UTF-16 services below implement the package operations; they do not require a SQL server or a JavaScript VM.

| Export | Native operation and checks |
| --- | --- |
| `Cassandra`, `MSSQL`, `MariaSQL`, `MySQL`, `PLSQL`, `PostgreSQL`, `SQLite`, `StandardSQL` | `SqlDialect` selects the stock language, word table and dialect tokenizer. `sql_language`, `sql_keyword_unit` and `language_data_sql` check tokens, word classes, case, dialect selection and language data. |
| `SQLDialect` | `SqlLanguage::define` / `define_units`, `spec` / `unit_spec`, `configure_parser`, `configure_language`, `name` and `utf16_data_facet` retain the custom dialect's tokenizer settings and facet. `stock_viewport_extension_utf16` installs the dialect without completion sources. `sql_dialect_support`, `sql_configured_rows`, `sql_wrappers` and `sql_raw_donors` check definition, renamed and unnamed configurations, node properties, tokenizer replacement by identity, strict context hashes, composed partial parsers and replacement trees. SQL has one top rule (`Script`), no LR dialect switches and no external specializers. |
| `sql` | `SqlLanguage::utf16_support`, `utf16_support_with`, `utf16_support_items`, `utf16_support_units` and `utf16_support_units_with` install the dialect, schema source and keyword source, in that order. `sql_schema_unit`, `sql_dialect_support`, `sql_worker` and the hosted pick below check service selection, option identity, initial coverage, viewport publication and edit effects. `utf16_extension` is also available as a synchronous bare parser; it is **not** the stock viewport worker. |
| `keywordCompletionSource` | `keyword_completion_source_utf16` and its builder variant retain result order, exact UTF-16 labels, optional uppercase conversion, option allocation and valid-for behavior. `sql_keyword_unit` checks implicit/explicit calls, quoted and qualified identifiers, comments and statement boundaries. |
| `schemaCompletionSource` | `schema_completion_source_utf16` accepts names and completion metadata. `schema_completion_source_items_utf16` also accepts shared exact-unit completion objects with native apply callbacks. `SqlUnitSchemaConfig::completion_source` accepts exact-unit namespace keys, generated names, defaults and explicit items. `sql_schema_unit`, `sql_dialect_support` and `sql_mounted` check nested and escaped paths, defaults, option replacement, aliases, quoted identifiers, result bounds, edit/pick transactions and scoped source lookup. An unquoted option keeps its identity and callback; a quoted copy uses its quoted label instead. |

## Exact-unit dialect definition

The [dialect and schedule capture](sql_exact_dialect.mjs) executes the archive, not a Rust model. Its [native replay](../sql_exact_dialect.rs) checks the following observations:

- `SqlUnitDialectSpec` supplies all six strings as unit slices: keywords, types, builtins, operator characters, special-variable prefixes and identifier delimiters. `define_units` owns them. Reconfiguration preserves the original spec and facet. Raw input and the installed state use the configured node rows.
- Word overrides keep insertion order except for JavaScript array-index keys. The builder sees the final class and, if requested, the uppercase units. The capture distinguishes isolated high and low surrogates, their pair, U+FFFD and an uppercase expansion next to an isolated surrogate. Several keys return the same option. Both subsequent queries and the apply callback receive that object.
- The schema compiler takes the opening delimiter from the installed language, not an unrelated scalar config. For a custom nonstandard quote, the pin retains the delimiters in the qualifier lookup key. Generated insertions use the exact opening and closing units. The Markdown fence test queries the same two registered sources before and after an outer edit; neither source applies to the host paragraph.
- Switching the installed language to StandardSQL starts with its own rows and scanner. Explicit donor reuse is different: a compatible group retains the custom keyword, quoted identifier, property and physical records in the StandardSQL result. A genuine JSON tree is visible by identity to a SQL wrapper but supplies no reusable SQL reductions.

## Schema configuration

- Use `SqlUnitSchemaConfig` for JSON strings that may contain lone surrogates. Supply keys and generated names as `Vec<u16>`, defaults as `&[u16]`, and explicit items as `Arc<PickedCompletion>`. Use `config.completion_source_for(&language)` for a direct query with a custom unit dialect or `language.utf16_support_units(false, config, false)` to install the stock bundle. The compiler owns its data. It splits dotted paths, looks up qualifiers, replaces equal labels and generates quoted insertions without decoding names.
- The [schema replay](sql_schema_unit.mjs) round-trips the configuration through `JSON.parse` before querying the pin. Its exact-key matrix has 148 queries and 34 accepted picks across all eight stock dialects and a case-insensitive custom dialect. It distinguishes a high surrogate, a low surrogate, a pair, U+FFFD and case variants. It checks duplicate keys, shared equal-label overrides, self labels distinct from keys, nested and escaped names, exact defaults and aliases, unresolved paths and quoted replacements. PLSQL double quotes produce strings, not identifier qualifiers. The Rust replay checks the registered source, accepted document units, range, caret, annotation and inverse edit.
- The existing byte API takes `String` names and metadata and uses UTF-8 byte positions. A unit string is representable there only if `String::from_utf16` succeeds. A position between the halves of a pair has no UTF-8 character boundary. Do not use lossy conversion: U+FFFD is a separate key. Use `try_spec` and `try_words` for scalar projections. `try_schema_completion_source` rejects a supplementary opening delimiter rather than inserting its full scalar. The unit source uses the first unit. Byte folds and wrapped parser ranges do not round a split endpoint to a neighboring byte.

## Parser, worker and mount checks

- `sql_raw_utf16`, `sql_configured_rows`, `sql_text_lines` and the SQL parity tests compare raw units (including lone surrogates), byte projections, matching brackets, folds, highlights, bidi and statement-local completion contexts.
- `sql_recovery_paths`, `sql_group_semicolon`, `sql_packing_edits` and `sql_repair_sweep` compare permissive repairs. The sweep checks terms, ranges, nesting and packed rows on 18,000 deterministic inputs. In particular, `{];];)`, `{)_))(([)};` and `,];(}[;)}}]` must produce the pinned trees, not a native branch-limit error. The sweep is a regression test, not a proof for all inputs.
- `sql_fragments`, `sql_repeat_ranges` and `sql_raw_donors` compare edit and disjoint-range reuse, including physical identities, buffer cutoffs, lookahead, inherited node properties and successive generations. `parse_utf16_with_donors` accepts multiple SQL publications and explicit open edges. A reused StandardSQL `div` inside a buffer **stays an identifier** under MySQL; new text uses the recipient scanner. A receiving wrapper sees the supplied intervals. Tests also cover strict errors, recovered donors, context hash mismatches and a deterministic scanner that observes the context changed by the reuse hook.
- `sql_worker` compares direct stops (including 0, 1, 7, 22, 3000, 3400 and EOF), token overshoot, astral comments and malformed text. It separately checks the **installed** `sql()` bundle against the archived language state and worker. For `"select 1;\n"` repeated 510 times, the state first publishes coverage 3000. The visible request at 3400 precedes EOF. An edit before idle and an edit after EOF compare the new coverage, tree and packing. The fixture freezes the state clock for these deterministic checks.
- Stock initialization and edit work use a 20 ms slice. `sql_parse_clock_utf16` supplies the clock for replay; delivery of an idle ticket takes a `SqlIdleClock`. The timed capture compares five initial and edited cutoffs, four successive idle wakes (including clock reads), and the packed trees. With a 101 ms debit, coverage remains 3000 but the next edit uses frontier 3436. With a 3001 ms debit, the worker publishes 3436 and stops requesting idle work. A wrapper that stops its first parser at 17 supplies the next parser with the open fragment 0..18; it does not make the state report the requested coverage for the short tree.
- `sql_mounted` installs a named custom dialect in a Markdown blockquote fence with disjoint ranges. It checks source-coordinate terms, configured properties, keyword and schema lookup, quoted identifiers and alias columns after an outer shift and inner edits. The initial 3000-unit partial tree supplies the next parse. The pin compares the shared record counts after edits (3304, 3358, 3309), not just the final cold tree.

## Hosted query and pick

The [X11 replay](../../../parity-tests/host-probes/x11/sql/README.md) drives the installed sources in live Chromium and GPUI in two configurations. The configured default table is `x` followed by a lone high surrogate. A second table ends in a lone low surrogate and has a different column. In the first configuration, typing `z` in `where z;` shows only the default table's `zza` and `zzb`. In the second, the table supplies only `zza`; `zzb` comes from the custom keyword builder, and only if it receives `[122, 122, 55296]`. ArrowDown selects `zzb`; Enter accepts it. The replay checks input handling, selected-row pixels and the annotated completion edit. This is a completed host integration check. It does not establish equivalence for arbitrary browser layout, DOM APIs or JavaScript callbacks. The SQL package exports no popup or database connection.

## Contract boundaries

- The default `SqlDialectSpec` and byte completion builders are scalar convenience interfaces. For unrestricted JavaScript strings use `SqlUnitDialectSpec` and the unit builder. The unit API does not decode arbitrary objects or accept values outside its typed configuration.
- Reusable SQL records require an original SQL publication with matching units in each selected interval. `SqlDonorSelection::foreign_interval` accepts an unrelated native tree for wrapper observation, not record reuse. Overlapping new intervals, stale maps and a replaced public tree do not supply records. An explicit result can donate again; it does not silently install editor checkpoints. This checked interface does not accept arbitrary foreign JavaScript `Tree` instances or fabricated `TreeFragment[]` objects.
- Native tokenizer, context, wrapper, keyword-builder and completion-apply callbacks run through typed Rust interfaces. The tests check their observable results under the supported contracts, not arbitrary VM side effects. Parser limits still apply. The infallible byte document facade has a bounded fallback; exact-unit parser calls can report errors.

## Verification result

All 31 SQL and associated parity captures matched their checked-in bytes on independent extraction. The exact-dialect JSON has SHA-256 `92385242c11ea577d891c17e9ac24b6435fca3252456416b94e8e343661ce084` (LF). The scoped language, SQL library, and parity runs below passed 88 tests. The two X11 replays matched the archived browser trace, including pixels and accepted edits. The final host and scoped language lint checks also ran with fixed non-SQL dependencies to isolate concurrent workspace changes. No full-workspace build is required to replay this evidence.

## Replay

The independent replay used the 6.10.0 archive (SHA-256 `d9f73b2312710b214c1410dbc5d0e5cf5c41dc7c9be762e07821a559ced2480e`). The loader also checks the lockfile integrity digest. Recapture from the repository root with the pinned archives already present:

```bash
set -eo pipefail
for source in crates/languages/tests/fixtures/sql_*.mjs; do
  base=${source%.mjs}
  product=$base.json
  test -f "$product" || product=$base.jsonl
  node "$source" target/cm-reference/archives | cmp - <(sed 's/\r$//' "$product")
done
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
cargo test --locked -p codemirror-languages --test 'sql_*'
cargo test --locked -p codemirror-languages --lib sql
cargo test --locked -p codemirror-parity-tests --test 'sql_*' --test language_data_sql --test unit_lr_bidi
```
