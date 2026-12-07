# Lint 6.9.8 migration audit

**Ready for package graduation on the lossless UTF-16 path.** The [captured module namespace](callback-config.txt) contains 12 runtime exports. The tables below cover all 12, the three exported types, configuration, and callback lifetime against `dist/index.d.ts` and `dist/index.js` from the pinned `@codemirror/lint` 6.9.8 archive. Chromium and a mounted GPUI editor agree on the five retained-source cases and the 16-step panel replay. This is a lint-package result, not a claim about every downstream editor or OS.

| Exports | Behavior and evidence |
| --- | --- |
| `setDiagnostics`, `setDiagnosticsEffect` | Publish in result-document coordinates. The helper installs lint when absent; the bare effect does not. The lossless batch API retains identity, including across partial provider publications. [Range replay](../../../tests/lint_unit_ranges.rs), [worker dispatch replay](../../../../lint/tests/lint_worker_dispatch.rs). |
| `diagnosticCount`, `forEachDiagnostic` | Count stored marker segments, not distinct source objects. Visit source identities with current endpoints; the payload keeps the original endpoints. The range replay covers overlap, points, clipping and edits inside surrogate pairs. |
| `nextDiagnostic`, `previousDiagnostic`, `lintKeymap` | Navigate in stored marker order, with distinct wrap rules. Selection and hover activation are separate transactions. The stock bindings are Mod-Shift-m and F8; there is no stock Previous binding. [Navigation](../../../tests/lint_next_navigation.rs), [lossless key routing](../../../tests/utf16_basic_setup_lint_keys.rs). |
| `openLintPanel`, `closeLintPanel` | Opening an open panel still requests focus but needs no transaction. Closing a closed panel declines. [Panel lifecycle](../../../tests/utf16_lint_panel.rs), [lossless panel keys](../../../../lint/tests/lint_unit_panel_keys.rs), [X11 transcript](browser.txt). Escape closes and focuses the editor. Enter focuses the editor without closing. Clicking the close control removes it without focusing the editor. |
| `linter`, `forceLinting` | A null source contributes configuration; force only starts pending work. The host executes futures and drives the clock. Results accumulate in completion order with a 200 ms partial-publication gap. `complete_for` and `take_due_for` check the current document **before dispatch**. A current unrestricted result can reinstall removed lint; an equal-content replacement is not the same lossless document. The lossless worker replay checks the public effect payload, identity, effect count, selection and reveal flags. Use the older checked plans when delivery must be queued; they deliberately ignore a removed or reinstalled revision. [Scheduling](../../../../lint/tests/lint_unit_providers.rs), [pinned transactions](../../../../lint/tests/fixtures/lint_worker_dispatch.mjs). |
| `lintGutter` | Group filtered rows by stored line, aggregate markers strictly inside widgets, capture the tooltip filter at marker creation and read the delay at entry. Motion resets pending dwell. Mouseout cancels pending dwell. After opening, the strict ten-pixel margin and tooltip descendants keep it open. Text updates have a separate mapping and hide policy. [Filtered captures](../../../../lint/tests/lint_unit_gutter_tooltip.rs), [pointer clock](../../../../lint/tests/lint_gutter_pointer.rs), [X11 input](input.c). |

**Exported types.** `Diagnostic` carries severity, original range, source, message, mark class and actions. `DiagnosticMessageRenderer` lets a producer and host agree on a view and return type. The host creates the custom element when it creates a row; it can fall back to the literal message for an unsupported type. `Action` resolves the live marker range by diagnostic identity. Panel access keys and the 100 ms suppression for paired button events are distinct. `LintSource` supports immediate and deferred results. See the [action replay](../../../../lint/tests/lint_tooltip_actions.rs) and [retained panel presentation](../../../../lint/tests/lint_panel_presentation.rs).

## Configuration and identity

| Setting | Default and combination in the lossless linter |
| --- | --- |
| `delay`, `needsRefresh` | 750 ms if no delay is specified, otherwise the maximum explicit delay. Refresh predicates are ORed in order and are skipped on an already qualifying document or configuration change. The first timer wake can start the scan up to 10 ms before a moved deadline. [Clock and registration tests](../../../../lint/tests/lint_unit_providers.rs). |
| `markerFilter`, `tooltipFilter` | No filtering by default. Compose in registration order. Reusing the same leading callback does not apply it twice. Use `shared_marker_filter` or `tooltip_filter` to share callback identity between registrations. The tooltip filter changes the displayed list, not the stored markers. |
| `hideOn`, `autoPanel` | A null hide result uses the stock publication/anchor-line rule. Combined callbacks stop on true; otherwise the last result wins. Automatic opening defaults to off; any true input enables it. It tests the **unfiltered** publication length and can close the panel when edits remove the remaining markers. [Body configuration replay](../../../../lint/tests/lint_unit_config_schedule.rs). |
| Gutter `hoverTime`, `markerFilter`, `tooltipFilter` | Separate settings: 300 ms, no marker filter, no tooltip filter. Repeated explicit settings must agree; conflicting callbacks do not compose. Gutter-only changes do not reschedule the body linter. The bare diagnostics effect can populate a gutter without body lint. Pressing an actual button then reports a missing field; it does not run the action. A checked state-only planner can decline instead. |

The [callback capture](callback-config.mjs) registers the same source four times. Four references to its one diagnostic reach the public effect. Filters A, A, B, A run as A, B, A; `diagnosticCount`, visitation, and the panel each report one. Replacing the diagnostic with an equal new object must not retain its controls. `Action::button_label` provides the exact accessible name and underline index: panel buttons use their assigned key, tooltip buttons have none. The [native test](../../../../lint/tests/lint_callback_config.rs) checks the pin's punctuation rather than normalizing it.

## Host check

The Chromium oracle and GPUI scene each create a two-pane merge view. A forced source runs on read-only A while B owns focus. The XTEST driver sends pointer motion, a close-button click and keyboard input on a private Xvfb display. It reads window pixels to check that the custom message is painted. The transcript compares both documents, focus, gutter and panel messages, the selection, and the transactions delivered to A. `tx` entries are `docChanged:explicitSelection:scrollIntoView:effectCount`. Internal merge chunk synchronization is not a lint dispatch.

The read-only Backspace command leaves the selected range intact. The trusted `Patch` action explicitly dispatches an edit and changes only A. A retained panel row still says `review:old`; reopening it asks the renderer again and shows `review:old!0`. A product that forbids all edits in a review pane must enforce that policy at its transaction boundary.

From the repository root on Linux:

```sh
probe=crates/parity-tests/host-probes/x11
capture=crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs
node "$capture" "$ARCHIVES" "$CHROME" @codemirror/merge,@codemirror/lint \
  "$probe/lint-review/browser.mjs" "$probe/lint-review/driver.mjs" | diff -u "$probe/lint-review/browser.txt" -
node "$capture" "$ARCHIVES" "$CHROME" @codemirror/lint "$probe/lint-review/counterexamples.mjs" | diff -u "$probe/lint-review/counterexamples.txt" -
node "$capture" "$ARCHIVES" "$CHROME" @codemirror/lint,@codemirror/commands \
  "$probe/lint-review/scroll.mjs" "$probe/lint-review/scroll-driver.mjs" | diff -u "$probe/lint-review/scroll.jsonl" -
node "$capture" "$ARCHIVES" "$CHROME" @codemirror/lint \
  "$probe/lint-review/button-remount.mjs" "$probe/lint-review/button-driver.mjs" | diff -u "$probe/lint-review/button-remount.txt" -
node "$capture" "$ARCHIVES" "$CHROME" @codemirror/lint \
  "$probe/lint-review/retained-source.mjs" "$probe/lint-review/retained-driver.mjs" | diff -u crates/lint/tests/fixtures/lint_retained_source.txt -
node "$capture" "$ARCHIVES" "$CHROME" @codemirror/lint \
  "$probe/lint-review/callback-config.mjs" "$probe/lint-review/retained-driver.mjs" | diff -u "$probe/lint-review/callback-config.txt" -
bash "$probe/replay.sh" --build-only "$SCRATCH"
(cd "$SCRATCH" && bash "$OLDPWD/$probe/lint-review/replay.sh")
```

## View-dependent callbacks

[Chromium](counterexamples.mjs) and the [lossless GPUI editor](live.rs) produce the same [transcript](counterexamples.txt). The installed linter reads the view's visible ranges. The Diagnostics access key dispatches an insert, then a separate explicit selection with reveal, then moves **platform focus** from the list to the editor. The ordinary selection is `0:4`. The replay also clicks the panel button and the body hover button. A panel button press runs the action; the click does not repeat it, but the list then selects the tracked row (`0:3`). See [the button transcript](panel-button.txt). To capture this variant in Chromium, send bubbling, cancelable `mousedown` and `click` events to `.cm-panel-lint .cm-diagnosticAction` instead of sending the access key, then read the main selection. In the read-only hover case the platform timer starts the source. A transaction filter changes the second selection to `2:1`, Backspace declines, and the document remains `abc!`.

Use `LintSource::with_view` or `asynchronous_with_view` in a UTF-16 batch `linter`. The extension owns one scheduler per view. Use `lint_wait_time` and `poll_linting` for timers or `force_linting` for pending work. The platform executes the returned futures and publishes with `complete_for` and `take_due_for`. Do not also feed a separate session the same view updates. A hosted refresh predicate receives the complete accepted `view_update`. [The scheduler test](../../../../lint/tests/lint_hosted_view.rs) changes the viewport to two disjoint ranges, one inside a surrogate pair, without changing the document.

Use `Action::with_view` and route panel keys, panel buttons, and retained tooltip buttons through `run_action`. The action reads the live editor, dispatches synchronously through its normal filters, and requests host focus. A filtered first edit cannot supply the length or selection for the second dispatch. The gutter test checks this boundary and rejects duplicate and stale button events.

The [original GPUI body hover](../lint_probe.rs) now binds filtered rows and button events to the active tooltip ID for both pointer and navigation hovers. The overlap replay checks the second row's painted background and clicks its button: `aéb céd` becomes `a猫b céd`, with one action call. Mapped hovers retain their captured rows instead of resolving a new list at the old segment start.

### Retaining the editor after an await

The [Chromium source](retained-source.mjs) captures its view at invocation, waits, then reads the state and visible ranges. The [GPUI scene](retained.rs) waits on the UI executor and reports visible lines from the laid-out scroller. Both move from the first lines to the last lines of a 500-line document. The comparison checks that the first position is no longer visible and the last visible range ends at the live document length. It does not require identical renderer overscan. The source selects the new endpoint, requests focus, and returns the same diagnostic object that the visitor checks. The [transcript](../../../../lint/tests/fixtures/lint_retained_source.txt) compares the public dispatch with listener notification; they are not the same after destruction.

| While the source waits | Read on resume | Result |
| --- | --- | --- |
| Scroll and select | New visible ranges and selection, original document | Published; editor receives focus. |
| Edit and scroll | Edited length, new visible ranges | Callback dispatch succeeds; old run publishes nothing. |
| Remove the linter | Live state without the plugin | The unchanged document accepts the result and reinstalls lint state. |
| Destroy the editor | Last state and visible ranges, no focus | The selection and diagnostic reach detached state only. No window, listener or plugin is reactivated. |
| Edit, scroll, then destroy | Edited state and final ranges, no focus | Detached selection changes; the original run is still stale. |

Use `LintSource::with_retained_view` and one `LintViewDriver` per mounted editor. Call `force` or `poll` on that driver; it uses the installed scheduler, not a second clock. Run synchronous source setup in the outer closure and poll the returned futures on the owning UI thread, outside `with_host`. Each `read()` takes a fresh snapshot. `dispatch` and `focus` use the originating host, not the active pane. Drop the driver on unmount. Detached dispatch still applies state filters and fields, but cannot call a destroyed host's custom dispatcher. Deliver each result with `RetainedLintBatch::complete`, and handle partial wakes with `take_due`; both compare the **invocation document** at dispatch time. An edit inside the callback does not retarget the run to its new document.

An action routed through `with_host` can take `ActionHost::retained_view()` for later work. Use the borrowed host during the action. A custom message renderer can accept a `RetainedLintView` and clone it. No mutable view borrow crosses an await; reentry during exclusive access returns an error. The [native lifetime tests](../../../../lint/tests/lint_retained_source.rs) also cover disjoint ranges, filtered callback dispatch, two editors with shared registrations, and a stale partial wake after an equal-text edit.

## Scrolling, option lifetime and accessibility

The [16-step Chromium capture](scroll.jsonl) and [lossless GPUI replay](scroll.rs) use a 60 px list with 12 diagnostics. One custom message is 100 px tall. End reveals the last option at offset 260. Entering the tall option from below reveals its top at 200; entering from above reveals its bottom at 240. Treating every tall option as top-aligned fails the second check. `LintPanelPresentation::scroll_delta` uses measured row and list bounds. It ignores a delayed measurement for a different active option. The host applies the delta to the list, not to the editor.

The [X11 driver](scroll-atspi.mjs) checks the painted selection band, scroll offset, editor selection and platform focus against Chromium. On a private AT-SPI bus it reads listbox, option and close-button roles, translated names, the selected option, and active-descendant focus. Inserting a supplementary character maps the selection without recreating the row. Backspace on the selected range removes it and selects its successor in the list, without moving the editor caret to the successor. Deleting the last option leaves no active descendant even though ten options remain. PageDown does not select one. Switching phrase maps replaces the French listbox with a Spanish one, drops list focus, and calls the renderers against the edited document. Empty lists have one translated, unselected option.

Use `get_lint_panel(view).presentation()` for exact UTF-16 labels and option IDs. Key a host list by `instance` and its controls by row ID. Bind a `PanelRowButtons` to that ID, not the index or diagnostic. Recheck the ID after a callback before selecting a clicked row. The [button capture](button-remount.txt) holds the pointer down while the action edits, selects, closes and reopens the panel around the same diagnostic, then focuses the editor. Release does not activate or select the replacement row: the selection remains `0:4`, not `0:3`. The [native binding tests](../../../../lint/tests/lint_unit_panel_presentation.rs) also check reordered identities, stale events, isolated UTF-16 units in phrases, and scaled reveal calculations.

## Verification scope

- `cargo test --locked -p codemirror-lint --all-targets`: 66 tests. `cargo fmt -p codemirror-lint -- --check` and `cargo clippy --locked -p codemirror-lint --all-targets -- -D warnings` pass.
- The lint, setup-lint, JSON-lint and ESLint parity targets add 81 passing tests. The complete lint-review X11 replay and target Clippy checks also ran against an isolated copy of the prior audit dependencies with the final lint sources and probes. Concurrent changes in other crates interrupted live workspace rebuilds. These are scoped checks, not a workspace-wide build result.
- `retained.sh` compares five real GPUI runs with the pinned transcript, including platform focus. It runs at the end of `lint-review/replay.sh`, after the AT-SPI check. The unit replay does not use a wall clock to release its futures.

## Limits of the evidence

- The byte publication effect has one identity. Both effect getters now return the same `StateEffectType<Vec<Arc<Diagnostic>>>`; callers constructing the bare effect must pass identity handles. Value helpers still accept `Vec<Diagnostic>`. The [worker check](../../../../lint/tests/lint_review_worker.rs) listens only to `set_diagnostics_effect()`. The optional checked/queued worker plans and the UTF-16-to-byte import are separate native protocols, not the ordinary public effect.
- Byte offsets cannot identify a surrogate interior. Byte source and action callbacks remain state-based. Use the lossless batch interfaces for view-dependent callbacks or arbitrary unit endpoints.
- `asynchronous_with_view` borrows at invocation and can send captured data to a worker. `with_retained_view` keeps UI-thread access. Neither provides a browser DOM. The platform owns the executor, timers, elements, focus delivery, and layout; the package owns when it requests those operations and which state and diagnostic identities it uses.
- The scroll capture uses real GPUI and Chromium windows, fixed row heights and unit display scale. It does not establish wrapping at other fonts or scales, scroll behavior in a downstream editor, folded-widget hit geometry, arbitrary custom element accessibility, or screen-reader speech. The platform tree check covers Linux AT-SPI, not macOS or Windows accessibility.
