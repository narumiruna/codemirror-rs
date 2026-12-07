# State 6.7.6 package audit

The verified ESM entry of `@codemirror/state` exports **29 runtime names**. This is not a count of TypeScript types or class members. Each row identifies a Rust entry point and a behavior replay under `crates/state/tests/`. The table records evidence, not a claim that every member or input works.

| Runtime export | Rust entry point | Behavior replay |
| --- | --- | --- |
| `Annotation` | `Annotation`, `TransactionPlan::annotation` | [first matching annotation](../utf16_transaction_hooks.rs) |
| `AnnotationType` | `AnnotationType::new`, `of` | [definition identity](../utf16_transaction_hooks.rs) |
| `ChangeDesc` | `utf16::{ChangeDesc, numeric::ChangeDesc}` | [map modes, inverse and Number sections](../number_geometry.rs) |
| `ChangeSet` | `utf16::{ChangeSet, numeric::ChangeSet}` | [apply, invert, compose and rebase](../number_geometry.rs) |
| `CharCategory` | `CharCategory`, `utf16::CharCategorizer` | [word, space and other](../utf16_word.rs) |
| `Compartment` | `utf16::Compartment` | [replace, remove and restore](../utf16_extension_graph.rs) |
| `EditorSelection` | `utf16::{EditorSelection, numeric::EditorSelection}` | [normalize, map and serialize](../number_geometry.rs) |
| `EditorState` | `utf16::{EditorState, numeric::EditorState}` | [configured creation](../utf16_state_config.rs), [fractional graph, language data and JSON](../number_graph.rs), [result projections](../number_projections.rs), [Number word queries](../number_word.rs), [Number per-range plans](../number_range_edit.rs) |
| `Facet` | `utf16::Facet` | [ordered inputs](../utf16_facet_dependencies.rs), [fractional dependencies, equal outputs and slot reuse](../number_dependencies.rs) |
| `Line` | `utf16::{Line, numeric::Line}` | [line text, number and boundaries](../numeric_text.rs) |
| `MapMode` | `MapMode`, `ChangeDesc::map_pos` | [four position mapping modes](../number_geometry.rs) |
| `Prec` | `Precedence`, `Extension::with_precedence` | [nested extension order](../utf16_extension_graph.rs) |
| `Range` | `utf16::{UnitRange, numeric::Range}` | [integer bounds](../utf16_range_set.rs), [fractional bounds](../number_ranges.rs) |
| `RangeSet` | `utf16::{RangeSet, numeric::RangeSet}` | [iteration and seek](../state_public_api.rs), [unit spans](../utf16_range_set.rs), [fractional updates, joins, spans, mapping and comparison](../number_ranges.rs) |
| `RangeSetBuilder` | `utf16::{RangeSetBuilder, numeric::RangeSetBuilder}` | [ordered integer](../utf16_range_set.rs) and [fractional construction](../number_ranges.rs) |
| `RangeValue` | `RangeValue` trait | [point, side, equality and mapping policy](../utf16_range_set.rs) |
| `SelectionRange` | `utf16::{SelectionRange, numeric::SelectionRange}` | [metadata](../utf16_selection_metadata.rs), [fractional endpoints](../number_geometry.rs) |
| `StateEffect` | `utf16::StateEffect` | [keep, replace and drop mapped effects](../state_public_api.rs) |
| `StateEffectType` | `utf16::StateEffectType` | [mapping and definition identity](../state_public_api.rs), [Number effect maps through protected and rejected edits](../number_transactions.rs) |
| `StateField` | `utf16::{StateField, numeric::StateField}` | [dependencies and comparison](../utf16_state_audit.rs), [shared registrations](../state_package_fields.rs), [ordinary callbacks on incomplete selections](../number_projections.rs) |
| `Text` | `utf16::{Text, numeric::Text}` | [child sharing](../text_children.rs), [numeric slicing and iteration](../number_geometry.rs) |
| `Transaction` | `utf16::{PreparedTransaction, TransactionPlan, Transaction}` | [cached result and observer timing](../utf16_transaction_result_state.rs), [Number plans, filters and extenders](../number_transactions.rs) |
| `codePointAt` | `utf16::numeric::code_point_at` | [paired, lone and missing units](../numeric_helpers.rs) |
| `codePointSize` | `utf16::numeric::code_point_size` | [Number size branch](../numeric_helpers.rs) |
| `combineConfig` | `combine_config_values`, `combine_config_objects`, `combine_config_with_host` | [primitive inputs and accessor receivers](../state_package_config.rs), [prototype conflicts](../config_prototype.rs), [stock Number and String rules](../number_graph.rs), [live traps](../config_observations.rs), [native config rules](../native_config.rs), [native host replay](../native_realm.rs), [optional Node control](../config_realm.rs) |
| `countColumn` | `utf16::numeric::count_column` | [tab stops and endpoints](../numeric_helpers.rs) |
| `findClusterBreak` | `utf16::numeric::find_cluster_break` | [numeric offsets](../numeric_helpers.rs), [Unicode extender policy](../utf16_cluster.rs) |
| `findColumn` | `utf16::numeric::find_column` | [strict miss and tab interior](../numeric_helpers.rs) |
| `fromCodePoint` | `utf16::numeric::from_code_point` | [exact UTF-16 output](../numeric_helpers.rs) |

## Configuration boundary

`combine_config_values` consumes one config at a time. A String iterator yields a surrogate pair as one element; `Object.keys` of that element yields two unit indices. Boolean and Number inputs have no enumerable own fields. Nullish inputs fail at `Object.keys`; nullish defaults do nothing. The rule table is consulted only at a conflict. `Object` as a rule boxes the **current** value. String indices and `length` are read-only, including when inherited by the result. Primitive slots are not inherited. String JSON uses conversion after `toJSON`; Boolean JSON reads the slot.

Own and inherited getters receive the object being read, not the descriptor owner. Hidden own defaults mask inherited names. An inherited rule does not resolve a conflict. Looking up a descriptor or shadowing it does not run its getter. A getter can retain its receiver before a later assignment. The retained handle reads `later === 7` and has the result's identity. Ordinary inputs and rule descriptors remain immutable by default. Use `LiveConfigObject` to define or delete a native descriptor while readers retain the table. `ConfigReadHost` can intercept a merge read and return an error. `ConfigObject::function` receives a method receiver or `None`, all arguments, and can return an error. `combine_config_try_values` pulls fallible Rust iterators lazily and drops them on failure. Use `combine_config_with_host` for other property models. Use `combine_config_iter_with_host` for a live input iterator. Its host must close the iterator after a visitor error and must not fetch the next input early. The [realm replay](config_realm.mjs) tests this path with real property operations. The Rust merge loop controls the operation order; the host does not call the reference merge. Cases include an Intl method, a RegExp and replacement callback, BigInt and Symbol values, a retained result, deletion during defaults, an accessor that throws, a failed native brand check, and iterator cleanup on a rule or iterator failure.

## Numeric editor boundary

`numeric::EditorState::with_extensions` compiles the same extension tree and resolves the same field and facet slots as the checked editor. Fields can provide extensions and depend on other fields and facets. Number language-data providers receive the original position and side. Compartment changes initialize new slots on the starting geometry before updating result slots. Named codecs use the same registration and restore order. A retained state keeps its old values. `EditorState::to_checked` transfers the installed graph without evaluating it again; `StateSnapshot::to_checked` transfers geometry and basic policies only.

`numeric::EditorState::prepare_transaction` merges original or sequential plans, then runs change filters, transaction filters and extenders. `update` runs hooks; `apply` accepts a resolved plan. Prepared transactions cache result-state evaluation. A checked candidate can expose a Number selection without installing a checked editor with an invalid main. Ordinary fields and facets can read the range count without reading the main. A field that actually reads a missing main fails. A replacement transaction can repair the selection if earlier callbacks do not require its main. The replays check call counts, previous values, explicit selections, mapped effects, invalid configurations, and signed zero.

`numeric::EditorState::word_at` passes the original offset to language data and truncates only the UTF-16 slices used to classify a cluster. `to_text`, `replace_selection` and `change_by_range` use the configured line separator and Number geometry. Per-range callbacks run in selection order; earlier effects map through later edits, and later effects map through the rebased earlier edits. Planning does not run transaction hooks. The [fractional per-range replay](../number_range_edit.rs) checks callback order, effect mapping, document lines, explicit selections, and the first callback failure.

## Scope of the result

All 29 exports have behavior evidence. The fractional field, marker, edit, language-data, and three stock-method witnesses in [the original package fixture](state_package.json) now pass. For example, a `.25` field projects to `1.25`, radix 2 formats `.5` as `"0.1"`, and a boxed `"abc"` sliced at `1,2` yields `"b"`. These results do **not** establish unrestricted native package parity:

- The checked editor cannot represent fractional offsets, a missing main, or signed-zero coordinates. Use the Number editor and Number callback variants for those operations. Checked-only hooks, effects, observers and language-data providers cannot consume arbitrary Number inputs. Reads that require unavailable checked geometry return an error. Translating an infallible checked accessor failure to a callback error requires `panic=unwind`; `panic=abort` builds reject partial callback views before invoking the callback.
- The ordinary merge now calls Number `toLocaleString` through `formatjs_intl_numberformat` with compiled CLDR records. For example, a boxed `1234.5` with `de-DE` and `minimumFractionDigits: 2` returns `1.234,50`. The replay includes currency, percent, rounding, numbering systems, negative zero, nonfinite values and invalid options. The provider owns its locale data and fallback; it does not query Node or promise identical data to every ICU installation.
- `replace` and `replaceAll` accept literal units or a native `ConfigObject::regexp`. `regress` searches UTF-16 (Unicode mode) or individual units. Native callbacks receive captures, the unit offset, original String and optional named groups. On boxed `baa`, `/[ab]/g` and an offset callback produce `012`. The archive also tests zero-width matches, unpaired surrogates, replacement templates, global flag errors and exceptions. This search operand is not a general mutable RegExp object: custom `exec`, mutable `lastIndex` and symbol protocols are not implemented. A replacement callback requiring an undefined receiver must use `ConfigObject::function`, not the older receiver-bound `combiner`.
- The Number table also executes `parseInt` and `parseFloat`. The String table covers scalar indexing and search, concatenation, padding, repetition, case conversion, normalization, well-formedness, trimming, HTML wrappers, and static unit/code-point construction. It does not execute String `match`, `matchAll`, `search`, `split`, `localeCompare`, locale-specific case methods, or static `raw`. Built-in descriptor mutation via `__defineGetter__`, `__defineSetter__` or the prototype setter is not a general native rule. BigInt and Symbol values have native equality and callback representations, not their complete constructor/prototype APIs. Symbol keys are excluded from string-key enumeration. `ConfigReadHost` is a merge-read interceptor, not a general Proxy, JS array, exotic iterator or realm implementation.
- The [fractional marker comparison](../number_ranges.rs) checks range, point and boundary callbacks in new-document coordinates, including shared chunks and fractional point-size thresholds. This evidence concerns the tested Number cases; it does not make the checked marker API accept nonintegral offsets.

## Reproduction and gates

Run at the repository root with Node and `tar` on `PATH`. The stored String prototype name order is from Node 26.6.0; the host supplies these built-ins, not the state package. On Windows, use the system `tar.exe` before Git's `tar.exe` so absolute drive paths are not treated as remote archives.

```sh
node crates/state/tests/fixtures/state_package.mjs target/cm-reference/archives > target/state-package.json
diff --strip-trailing-cr crates/state/tests/fixtures/state_package.json target/state-package.json
cargo fmt -p codemirror-state -- --check
cargo clippy -p codemirror-state --offline --locked --all-targets -- -D warnings
cargo test -p codemirror-state --offline --locked --all-targets
cargo test -p codemirror-state --offline --locked --doc
cargo test -p codemirror-state --offline --locked --test config_realm -- --include-ignored
```

The generator verifies SHA-512, name, version, license and dependency resolution before importing the extracted entry. It uses neither the network nor the preinstalled `node_modules`. `state_package_audit.rs` compares the observed names with the pin manifest and the rows above. The default Rust tests replay saved results without Node. The opt-in `config_realm` test requires Node. For the native captures, run `native_config.mjs`, `config_realm.mjs`, `number_word.mjs` and `number_range_edit.mjs` against the same archive directory and compare their outputs with the adjacent `.jsonl` files. `native_realm.rs` uses Rust providers for every saved realm observation, including live default deletion and iterator cleanup. It tests the failed brand with a slotless native receiver, not a Proxy implementation. Run `uv run python crates/state/tests/fixtures/native_package.py SCRATCH` with a D: or WSL scratch directory outside the workspace to replay these APIs through an extracted `.crate` from an independent consumer. For the additional Number captures run `number_graph.mjs`, `number_dependencies.mjs`, `number_projections.mjs` and `number_transactions.mjs` with the same archive directory and compare each output with its adjacent `.jsonl` file.
