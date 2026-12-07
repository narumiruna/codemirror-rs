# Legacy mode differential audit

**The four named promotion gates pass against `@codemirror/legacy-modes` 6.5.5.** The 564-row matrix covers 144 concrete exports, the listed configurations of all seven factories, and the CSS table. This is evidence for the native interfaces below, not a claim that a byte cursor can represent every JavaScript position.

## Rendering a scalar editor document

Call `mode.render(state.text(), settings)` on a `LegacyMode`, `SimpleMode`, `LegacyClike`, or `LegacyPython`. This query uses the stock lexer, not a second set of highlight rules. It parses the current snapshot on request; it does not read a viewport stage. Each `LegacyRenderSpan` gives:

- `units`: the exact logical UTF-16 range. Each stored line break counts once.
- `bytes`: the original UTF-8 range, or `None` when either endpoint splits a scalar. Use `units` in that case. Do not slice at an estimated byte position.
- `tags`: the resolved stream highlight tags.

The scalar document is never rewritten. On `🧪build(x)`, the CMake definition spans units **1..7**. There is no byte position for its start. The byte-only parser and viewport now report `NoProgress` instead of publishing a definition that starts at byte 4. For adjacent tokens with matching styles, the byte adapter can consume through the next exact scalar boundary. The unit query preserves the stock merge policy. `cmake_supplementary_prefix` also compares *unmerged* lexer output with original unit endpoints.

In `simple-mode-half-transition`, the high surrogate switches to `low`, and the low surrogate switches to `done`. After replacing `x` with `🧪x` in `x\nx`, both byte highlights are representable. The byte stream processes both transitions and highlights the keywords at units `2..3` and `4..5`. In `split-render`, the halves have different styles. The unit renderer returns both ranges; neither has a byte range. The callback reads the original low-surrogate suffix with `input_utf16()`. `try_input()`, `get()`, and `named()` expose only valid scalar strings; numbered and named unit captures do not have that restriction. `SimpleMode::token_utf16` reads raw, unmerged tokens from a unit stream.

## Inventory and edit checks

- The capture enumerates the pinned module namespace. `LegacyExport::from_export` resolves **144 distinct modes, seven factories and one table with five arrays**. The Rust replay compares `properties`, `colors`, `fonts`, `values`, and `all` with the arrays checked by the capture, including order and duplicates.
- For all 144 modes the matrix checks raw tokens, merged highlights and indentation before a line edit, after the edit, and after repair. `legacy_render` also compares the unit highlights and checked byte projections on accepted scalar `EditorState` snapshots with CRLF breaks.
- A second sweep starts with `🧪x` and edits its low surrogate. It covers all 143 advancing modes and the pinned Yacas failure. Nineteen more edits cover differently styled halves, isolated surrogates, Pug identifiers and strings, literal private-use characters, stored breaks and content CR/LF. `LegacyMode::parse_utf16` retains the original units. The scanner keeps BMP scalar values and maps each surrogate unit to a distinct supplementary scanner scalar. A single original unit cannot collide with that range. Tabs, token starts, chunk and line limits, and indent replay count original units, not the UTF-16 width of the scanner spelling. Editing one unit does not change the spelling of any other unit or require a new alphabet.
- A third sweep changes a letter to a closing quote on the second line of `head(\n\t"ab\ncd")\ntail\nend`. All 144 exports match raw tokens, document spans and signed indentation through the edit and repair. This exercises a quote and a delimiter on different lines; it is not an exhaustive syntax corpus.
- Signed indentation uses the stock state. With an indent unit of three, a root `end` returns −3 in Crystal, Julia, Lua, Oz, VB and both VBScript exports. Yacas returns −3 for `];`. Replacing the closer with `x` gives zero. The same root test now covers DTD, nginx, Smalltalk, Python and Cython, with their respective closers. `mkPython({hangingIndent:5})` returns −5 for root `else:`. The editor column remains zero. A stalled Yacas unit lexer reports `NoProgress` after ten attempts. Ceylon also stalls: editing `#a` to `#g` makes its number regexp return an empty match ten times at the `#`. The unit parser reports its original unit position and retains the old document.
- Pug validates an attribute binding without executing it. The `pug-lexical-redeclaration` edit now keeps `title` in JavaScript after `var x; let y;` changes to `var x; let x;`. The new rows distinguish a hoisted `var` from legal shadowing, sibling and nested function scopes, loop bindings, shared switch cases, parameters, class names and catch bindings. Directive and sloppy-mode controls cover restricted names and `with`. Pug also compiles regexp literals without executing them. Edits that reverse a range or quantifier, remove a group closer, or invalidate a named backreference change the next attribute boundary. A grammar pass locates sibling labels with equal-length masks. A second pass parses the original source with only the label escapes decoded. The final tree must confirm each substitution. Contextual `let` recovery requires a new source occurrence, not a numeric retry budget. These are checks on the public Pug lexer, not assertions about a standalone syntax predicate. The grammar plus early-error checks are **not** a complete ECMAScript compiler.
- The documented TOML progress safeguard is unchanged: where the pinned scanner can loop on a line terminator immediately after a string opener, the native scanner advances.

## Factory audit

| Factory | Observed in the pinned edit replay | Interface boundary |
| --- | --- | --- |
| `asn1` | Replacement vocabulary and supplementary prefixes | Word tables contain Rust strings. `multiLineStrings: false` does not disable the pin's truthy default. Private statement contexts do not supply an `indent` hook. |
| `clike` | All native config fields; state-aware character, token and indentation hooks; captured continuations; `Object.keys` completion order | State-aware callbacks and continuations read original UTF-16 units. The older shorthand hooks and Rust regexp overrides are native interfaces, not JavaScript objects. |
| `mkCSS` | Inline declarations, property table replacement, advancing fallthrough, `with_state_hooks` classifying `%open` by declaration context, resuming a custom continuation | Typed parser phase, frames, user data and continuation; style names are static strings. Prior token kind belongs to the native stream, not to a shared JS module. |
| `mkPython` | Keyword and builtin regexp fragments, captures and backreferences, supplementary input, and hanging indentation across an edit | Extra words use the pinned ECMAScript pattern construction. Separate lexical overrides use Rust regexes. |
| `simpleMode` | Indent/dedent, transitions, captures and callbacks, including input starting on a low surrogate | The bounded ECMAScript engine from `codemirror-stream-parser` handles legacy identity escapes, Unicode ignore-case word boundaries and duplicate group names in disjoint alternatives. A byte token cannot expose differently styled halves. Empty non-transition rules and pending-state copies have native progress and ownership rules. |
| `sql` | Keyword table, original supplementary text, `with_state_hooks` distinguishing `(` from `[`, replacing the scanner through a terminator edit | Hooks receive the delimiter stack, cursor and checkpoint-local data. [`sql_character_patterns.mjs`](sql_character_patterns.mjs) checks operator, bracket, and punctuation regexes on original UTF-16 units, including shared global and sticky lastIndex. Literal character lists remain available. |
| `mkXML` | Missing attributes and multiline tag indentation | The typed configuration represents sets, context grabbers and matching/indentation options. The upstream `caseFold` field is not read. |

## C-like callback result

`factoryCase: clike-state-hook` is now a passing replay: `key\nx` → `other\nx` → `key\nx` yields `atom` → `number` → `atom` on the unchanged `x`. Use `LegacyClikeConfig::callbacks` for the state-aware API. The older shorthand functions remain available.

[`clike_callbacks.mjs`](clike_callbacks.mjs) records base style and state **at callback entry**, raw cursor ranges and styles at exit, complete line checkpoints, language data, highlights and signed indents. The callback runs after the context update and definition check, but not on space, `comment` or `meta`. `Continue` preserves the style; `Unstyled` clears it. An empty or owned string is distinct from either result. The parser applies `styleDefs`, then sets `prev_token` from the definition marker, nonempty style or punctuation, then checks end of line. The callback can advance the cursor, inspect the full stack and mutate the current context, line state, continuation and caller data.

[`clike_callbacks.rs`](../clike_callbacks.rs) compares cold, edited and repaired documents. The `owned` edit resumes with `atom strong` in the saved state. The `resume` edit starts inside a scanner closure with a captured value no longer in the caller data. The `chunk` capture checks that the JS syntax tree reuses the same first chunk object (at least 512 units) across edit and repair. Native callback traces separately check that the unchanged prefix is not tokenized again. This is evidence of reuse on each path, not a claim of identical checkpoint placement.

## Promotion evidence

1. **C-like:** On `x🧪`, the callback reads one unit after `x`. Raw tokens are `atom` at `0..2` and `number` at `2..3`. In the edited two-line document the spans are `6..8` and `8..9`. Both render with `bytes: None`; the byte parser reports `NoProgress` at byte 6. No rounded byte token is published. `clike-joined-hook` checks the opposite case: equal `atom` styles on the two tokens join at the next byte boundary, and the following `y` still sees `atom` in `prev_token`.
2. **Python:** `do+` matches `doo`, not `dog`. `python-word-groups` checks capture numbering against the *combined* keyword regexp and checks builtin boundary matching. `python-word-units` matches a supplementary pair by its two original units. `try_mk_python` reports an invalid pattern at construction.
3. **Pug:** Eight and nine separate escaped sibling labels both leave `title` as an attribute. Raw tokens, spans and signed indentation match through insertion and repair. Neither label count nor source length has a special cutoff in label recovery.
4. **Unit alphabet:** `unit-alphabet` gives one Diff `inserted` span at `0..6402` after insertion of a lone high surrogate among all 6,400 BMP private-use values. `dense-line-cutoff` includes those values and **all 2,048 distinct surrogates**, twice. The Brainfuck span ends at unit 10,002 before and after the edit, as in the pin. The scanner codec also checks every one of the 65,536 input values for distinct spelling and exact offset recovery.

[`promotion_gates.rs`](../promotion_gates.rs) and [`legacy_unit_edits.rs`](../legacy_unit_edits.rs) run in the normal suite. The [stock worker replay](../../../parity-tests/tests/legacy_stock_worker.rs) checks lookup, signed indentation in the published editor, and the checked CMake byte error with a pinned unit-render fallback.

## Verification

The two crate suites passed 117 tests. The 68 relevant parity binaries passed 245 tests, including catalog lookup, namespace inventory, stock stream dispatch, and the published editor worker. No tests were ignored in either run. Clippy passed for both crates with warnings denied. All 38 legacy fixture files and all ten stream-parser capture files matched their pins; the separate pinned regexp scopes/sets recapture also matched.

## Reproduce

Use the local SRI-pinned archive directory. On Windows use the native `tar.exe` for archive extraction. Write captures under `target/` and compare them with the fixtures. The focused commands below include the promotion gates. For the full legacy fixture recapture, run each of the 38 generators in this directory; generators that request a browser also take the headless Chrome executable path. Ignore checkout CRLF differences only.

```sh
for f in clike_callbacks legacy_edit_matrix cmake_supplementary_prefix simple_mode_utf16; do
  node crates/legacy-modes/tests/fixtures/$f.mjs target/cm-reference/archives > target/$f.captured || exit 1
  diff --strip-trailing-cr -q target/$f.captured crates/legacy-modes/tests/fixtures/$f.jsonl || exit 1
done
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo test --locked -p codemirror-legacy-modes -p codemirror-stream-parser --all-targets
cargo clippy --locked -p codemirror-legacy-modes -p codemirror-stream-parser --all-targets -- -D warnings
cargo test --locked -p codemirror-parity-tests --test upstream_inventory --test legacy_stock_worker --test language_data_catalog_lookup
```
