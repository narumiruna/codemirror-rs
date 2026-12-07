# Autocomplete 6.20.4: installed behavior and remaining gates

**Do not promote the full package on this evidence.** The lossless source session and GPUI completion list are installed components. A match in the list probe is not a match for every API or every host.

## Pin and public surface

`package_inventory.mjs` extracts the local tarball, verifies the manifest SHA-512, imports `dist/index.js`, and checks its 30 export names against `docs/codemirror-upstream-exports.json`. It reads the declarations from the same archive. It reads defaults from an `EditorState` with the actual `autocompletion()` extension. The only instrumentation exports the config facet from a private scratch copy. `package_inventory.json` lists all 30 runtime exports, six type exports, the four context methods/getters, the fields of `Completion`, `CompletionSection`, `CompletionResult`, `CloseBracketConfig`, and all 18 `CompletionConfig` fields. The manifest source commit is `5e4c57ab8d0bfd0a8428c6c129741f4a47faa8fc`.

| Runtime exports | Native path and boundary |
| --- | --- |
| `CompletionContext`, `ifIn`, `ifNotIn` | `session::{CompletionQuery,if_in,if_not_in}` uses a supplied syntax path. UTF-16 deferred providers receive `CompletionRequest`: original state, position, explicit flag, and per-request abort listeners. This is not a generic `resolveInner` service on every installed UTF-16 language. |
| `completeFromList`, `completeAnyWord` | Byte and UTF-16 sources. Fixed lists can be installed without copying their items on each query. See `completion_list_utf16.rs` and parity `autocomplete_word_lines.rs`. |
| `autocompletion`, `completionKeymap`, `startCompletion`, `closeCompletion`, `acceptCompletion`, `moveCompletionSelection`, `setSelectedCompletion` | `utf16::autocompletion`, `ViewCompletions`, `completion_active_effect`, `set_selected_completion` and the command key dispatcher. Page moves use measured list height. Pointer picks bind to displayed handles; keyboard picks require a current, enabled publication. |
| `completionStatus`, `currentCompletions`, `selectedCompletion`, `selectedCompletionIndex` | `utf16::{completion_status,current_completions,selected_completion,selected_completion_index}` read the field in the supplied `EditorState`, not the live view. An enabled list shares its item array across selection changes. Disabled rows remain available for paint, not through the public selectors. |
| `insertCompletionText`, `pickedCompletion` | `insert_completion_text` prepares the edit; the pick paths annotate before filters. Source range, display label, and insertion can all differ. A trusted function-valued action supplies its own annotations. |
| `snippet`, `snippetCompletion`, `snippetKeymap`, `clearSnippet`, `nextSnippetField`, `prevSnippetField`, `hasNextSnippetField`, `hasPrevSnippetField` | Parsed `Snippet` templates, `PickedCompletion.snippet`, `snippet::utf16` field state, selection commands, and the snippet keymap. See `completion_snippet_action_utf16.rs` and `snippet_utf16_lifecycle.rs`. The completion-list host check does not exercise painting or pointer selection of snippet fields. |
| `closeBrackets`, `closeBracketsKeymap`, `insertBracket`, `deleteBracketPair` | `brackets::utf16` tracking/input extension, language data, insertion and pair deletion; separate keymap. `close_brackets_utf16.rs` checks pairing and quote context. Completion alone does not install paired input. |

## Config and result handling

- `activateOnTyping`, `activateOnTypingDelay`, `selectOnOpen`, `filterStrict`: `CompletionBehavior` facet. Absent fields keep the driver defaults; strict flags combine with OR. `compareCompletions`: `compare_completion_ties` or the constructor comparator. The default uses ICU root collation, not a browser locale preference.
- `override`: an ordered `Arc<[CompletionProvider]>`. An empty override masks language data. Removing the extension restores positional lookup. `activateOnCompletion`: predicate from the accepted state. `activation_order.txt` records two provider calls to the predicate and a third call by the plugin. Only the second provider restarts.
- `defaultKeymap`, `closeOnBlur`, `interactionDelay`, `updateSyncTime`: `CompletionInteraction`. The GPUI adapter delivers timer wakes and marks composition separately from ordinary key input.
- `aboveCursor`, `maxRenderedOptions`, `icons`: `CompletionDisplay`. The row window excludes section headers and continuation hits. The anchor includes results whose options did not produce any displayed row.
- `tooltipClass`, `optionClass`: GPUI style functions, not CSS or a browser cascade. `addToOptions` renders ordered native `OptionFragment`s. Each fragment supplies an element and its inline accessible text; decorative content has empty text. The option name uses that text at the fragment's position among the stock children. Stock positions are 20, 50 and 80. `positionInfo` receives measured list, option, info and available rectangles; it returns a native origin. `CompletionAppearance` also accepts section headers and selected-info factories. `addToOptions` receives the item, view and UTF-16 match spans. Selected info supports immediate content, an empty result, or a task. It ignores superseded replies, calls `destroy` only for mounted content, and sends task errors to the view's exception sink. Native immediate-mode style and row-content callbacks must support repeated paint. The adapter does not execute HTML, CSS or JavaScript supplied by a provider.
- `CompletionResult.{from,to,options,filter,validFor,getMatch,map,update,commitCharacters}` are source/publication data, not render callbacks. See the package's `completion_result_hooks_utf16`, `completion_deferred_utf16`, and `completion_pointer_utf16` tests. The GPUI adapter consumes the installed publication rather than creating a separate ready list.

## Independently observed cases

`configured_dialog.txt`, `request_scope.txt`, `request_rejection.txt`, and `activation_order.txt` are from mounted Chromium editors. The matching package tests install `autocompletion_with` in an `EditorView` and dispatch accepted transactions. They compare strict and fuzzy rows after reconfiguration, a reverse tie comparator, empty override, the lower endpoint of a forward selection, ordered abort listeners, and old rejection after a new successful publication. `ViewCompletions::settle` dispatches a filterable close on an owning plugin's rejection, then logs it. A wrong owner or second settlement does not close another list. The lower-level manual `resolve(Err(...))` API is not this view dispatch path.

The [X11 scene](../../../parity-tests/host-probes/x11/autocomplete/) mounts `NativeEditor` with `NativeCompletionList`. The probe installs two providers and supplies input; it does not draw its own options. Its C client locates the selected fill in the X window, samples rendered label, info and extra option content, then clicks the actual row. On a private accessibility bus another process follows the editor's controller relation and reads option names, synchronous info descriptions, selection, active focus and text. Chromium uses trusted key/pointer input, screenshots and its AX tree. The probe covers page-window replacement, filtered public versus retained disabled rows, live XKB dead-key input, ordinary commit keys, pick annotations, focus loss and removal. It also observes the callback order for immediate info on `one`, a held reply on `two`, replacement by `three`, late success from `two`, and cleanup of `three` on pick. It compares observables, not font rasterization or exact pixel coordinates.

`historical_state.txt` records selectors from retained Chromium states after view destruction, including an undispatched branch and a disabled refresh. The native field reduces accepted source state without retaining requests or timers. The worker publishes a result by transaction. `standalone.sh` builds `codemirror-rs` with the packaging script, extracts the `.crate`, and tests the public selectors from an independent Cargo consumer. That consumer also replays `key_order.txt`: a native decline before stock Escape, a native fallback after stock declines, and a state edit in a declining handler before stock Enter.

The mounted input transcript also checks a highest-precedence native command on `ArrowDown`: its first acceptance leaves the selected row unchanged; its next decline reaches completion. Runnable native commands and stock command groups use one ordered keymap in this route. In a read-only editor, Return declines but clicking the selected row applies it. Typing a matching commit character applies the row without inserting the character. The AX and AT-SPI option names include the custom badge text.

`placement.txt` compares a mixed Hebrew/Latin line in LTR and RTL editors. Chromium measures the rendered option and info marker; the X11 client locates both in window pixels. The probe resizes a live list from 900 to 300 pixels and checks the info inset and vertical side. Two centered controls require enough room on **both** sides before checking the default side. `TEXT_DIRECTION` supplies the same base direction to native shaping and popup placement; the direction is not inferred from the glyph at the anchor.

## Remaining boundaries

- The source worker has an explicit timer and reply boundary. `ViewCompletions::poll` and `settle` deliver publications to state. Mutating the low-level session directly does not dispatch a publication. The selectors test does not prove every filter that rewrites a result effect, every transient state within a synchronous retry loop, or all multi-transaction view schedules.
- Native edits reject invalid UTF-16 ranges. The installed commit-character listener and the row listener differ from the guarded Enter command. The caller-managed `commit_completion_character` helper uses the same character check. Ordinary text input still observes the read-only policy.
- Accessible text for arbitrary custom elements must be supplied by their producer. This is not browser name computation on an arbitrary subtree. The tested surface does not establish keyboard focus inside arbitrary child controls, accessibility action routing, snippet field paint, or IME candidate-window behavior.
- Layout uses measured GPUI elements and editor bounds, not DOM/CSS layout or a portal into the browser window. The checks do not establish identical font rasterization, inline bidi shaping of all custom rows, clipping by ancestor elements, or callback lifetime across all reconfigurations. An isolated surrogate has no native glyph.

## Replay

Run from the repository root. Use an existing CI target directory for Cargo. For GPUI, use the existing host build cache, Xvfb, XTEST, a private D-Bus session with AT-SPI, and the Linux Chrome for Testing 159.0.8154.6 executable. No remote provider is used.

```sh
f=crates/autocomplete/tests/fixtures
p=crates/parity-tests/host-probes/x11/autocomplete
cap=crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs
node "$f/package_inventory.mjs" "$archives" | diff -u "$f/package_inventory.json" -
node "$f/completion_pointer_utf16.mjs" "$archives" | diff -u "$f/completion_pointer_utf16.tsv" -
for name in configured_dialog request_scope request_rejection activation_order historical_state key_order; do
  node "$cap" "$archives" "$chrome" @codemirror/autocomplete "$f/$name.mjs" | diff -u "$f/$name.txt" -
done
node "$cap" "$archives" "$chrome" @codemirror/autocomplete "$p/browser.mjs" "$p/driver.mjs" | diff -u "$p/browser.txt" -
node "$cap" "$archives" "$chrome" @codemirror/autocomplete "$p/placement.mjs" "$p/placement-driver.mjs" | diff -u "$p/placement.txt" -
cargo test --locked -p codemirror-autocomplete --all-targets
cargo clippy --locked -p codemirror-autocomplete --all-targets -- -D warnings
CARGO_TARGET_DIR="$host_cache" bash "$p/replay.sh"
CARGO_TARGET_DIR="$package_cache" bash "$f/standalone.sh"
```
