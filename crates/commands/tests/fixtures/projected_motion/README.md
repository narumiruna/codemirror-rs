# Installed Commands on projected text

**Result:** 25/25 stock key steps in 11 projected scenes match the pinned Chrome selection, history and dispatch results. All 76/76 final glyph samples match. Neither of the two former discrepancies is an accepted result. [The export audit](exports.md) covers all 115 runtime names, including the 204-case installed binding test, the foreign history test, and all 102 bindings on editable and read-only Number views with a signed secondary range. A separate WPF control delivers Alt+Up, Ctrl+Z and Ctrl+Y to the Number view. The [signed dispatch matrix](exports.md#signed-dispatch) also covers all 102 exports after head recovery and compares repeated character, line and page selection on WPF and X11.

## Reference and host

`browser.jsonl` is from Chrome for Testing 159.0.8154.6 on Linux (Arial resolves to Liberation Sans). `wpf.jsonl` is from WPF on Windows build 26300 with Arial. The Commands 6.11.2 archive has SHA-512 `35b1fa43d966717bdff6ce7f98c248c0bd878e5d8d11db0dfdd0e57b31a768539080d679f5d4fb9dd2947f6d7f3c88c969c0ff4e2d887e2e13b0190ee961efb2`. The harness verifies the dependency pins in `docs/codemirror-upstream.json`.

Chrome installs `defaultKeymap`, `historyKeymap`, history, folding, line wrapping and the selection layer. The capture records the selection and transaction after `runScopeHandlers`. Rust uses UTF-16 Basic Setup, the installed fold and history fields, `plan_display`, `CommandKeyDispatcher` and the installed selection layers. A private HWND contains the wrapped text and the inline controls. The fold replaces offsets 9..23, including two stored breaks. A positive-side point decoration at 28 occupies 44 layout units but no document units.

- **Input:** WPF routes PreviewKeyDown and PreviewKeyUp through the control tree. The observed virtual key and modifiers go to the Windows stock dispatcher. These are injected window events, not physical keyboard or IME tests.
- **Wrapping:** [`ProjectedTextLayout.cs`](../../../src/native/wpf/ProjectedTextLayout.cs) is the reusable WPF coordinate adapter. A normal WPF trailing space can hang outside the wrap width. The adapter measures a nonbreaking space followed by a zero-width break opportunity. It maps both WPF symbols to the original document space. This implements the measured space advance and the soft break without modifying the editor document. Fold and point controls occupy their own inline boxes.
- **Hit testing:** the adapter uses `GetPositionFromPoint` to identify the inline and `GetCharacterRect` to measure cluster edges. At a shared glyph edge it checks the middle cluster first, narrows the search in base direction, and derives affinity from the chosen glyph half. The insertion direction of the nearest WPF `TextPointer` is not the hit glyph's side. Horizontal arrow commands still use a bidi cluster walk. Vertical and boundary commands receive measured document offsets. No browser row, head, association or scene name is an input to the WPF layout or hit calculation.
- **Presentation:** Chrome samples the mounted selection layer at visible glyph centers. WPF measures the centers independently and samples its rendered background bitmap. The test also checks primary, secondary and selection pixels on the composite bitmap. These diagnostic colors do not compare themes or complete screenshots.
- **Comparison:** document positions, associations, bidi levels, main indices and glyph membership are exact. Caret and glyph origins allow 5 horizontal and 3 vertical layout units for font metrics. Goals allow 0.1. These tolerances cannot admit a different row. Both captures store ranges as `[anchor,head,assoc,bidiLevel,goalColumn]`. Browser rectangles are `[x,y,width,height]`; WPF hits are `[x,y,pos,assoc]` and carets are `[x,y,height]`.

## Controls

| Scene | Result on both hosts |
| --- | --- |
| `joined` | At width 96, End moves both heads to 24 and 40. Shift+Home extends to 0 and 28. Selection undo and redo restore the two states. The forward caret at 28 is at the widget, not the first glyph on the next row. |
| `no-fold` | Removing the placeholder changes the first End target from 24 to 7. WPF content height grows from 120 to 168. |
| `no-widget`, `no-widget-room` | With no point widget at width 96, End reaches 40 with −1 association and Shift+Home selects 40→36. At width 104 the space fits on the Hebrew row: End reaches 37 and Shift+Home selects 37→24. Both results follow measured wrapping. |
| `wide`, `wrap-affinity` | At width 260 the heads merge at 40 and there are no secondary-caret pixels. At width 96 the first End reaches 24 and 48 on their preceding rows. Repeating End retries the full displayed block and reaches 40 and 54. With no geometry, installed End suppresses the default action but publishes no transaction. |
| `rtl-step`, `rtl-base` | The LTR-base Hebrew walk reaches 6 and 47. With an RTL base, physical Left reaches 11 and 27 at level 1. Shift+Right extends to 5 and 21 at level 2. End reaches 4 and 20, not the largest logical offset. |
| `vertical`, `vertical-next-edge`, `add-across-fold` | ArrowDown reaches 25 and 49 with +1 association. Shift+ArrowUp returns to 1 and 42 with −1. A different goal gives 26 and 50, then 2 and 43 with −1. WPF's first goal is 8.9; Chrome's is 8.890625. Ctrl+Alt+ArrowDown adds 25 as the new main caret between 1 and 42. |

## Replay

From the workspace root with the pinned archive directory and Chrome executable:

```sh
f=crates/parity-tests/tests/fixtures
p=crates/commands/tests/fixtures/projected_motion
for probe in "$p/browser" "$p/installed" "$p/line_edges" "$p/selection_edges" \
             "$p/candidate_fields" "$p/native_words" "$p/platform_keys" "$p/number_dispatch" crates/history/tests/fixtures/foreign_history; do
  node "$f/capture_browser_fixture.mjs" "$ARCHIVES" "$CHROME" @codemirror/commands \
    "$probe.mjs" "$f/capture_static_browser_driver.mjs" > /tmp/commands-capture.jsonl
  diff --strip-trailing-cr -u "$probe.jsonl" /tmp/commands-capture.jsonl || exit 1
done
node "$f/capture_browser_fixture.mjs" "$ARCHIVES" "$CHROME" @codemirror/commands,@codemirror/lang-json \
  "$p/number_heads.mjs" "$f/capture_static_browser_driver.mjs" > /tmp/number-heads.jsonl
diff --strip-trailing-cr -u "$p/number_heads.jsonl" /tmp/number-heads.jsonl || exit 1
for probe in "$p/setup_candidate" "$p/number_setup"; do
  node "$f/capture_browser_fixture.mjs" "$ARCHIVES" "$CHROME" codemirror \
    "$probe.mjs" "$f/capture_static_browser_driver.mjs" > /tmp/setup-fields.jsonl
  diff --strip-trailing-cr -u "$probe.jsonl" /tmp/setup-fields.jsonl || exit 1
done
```

On Windows with Windows PowerShell:

```sh
export PATH="$HOME/scoop/apps/rust/current/bin:$PATH"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
cargo test --offline --locked -p codemirror-parity-tests --test projected_command_keys -- --nocapture
cargo test --offline --locked -p codemirror-parity-tests --test installed_command_exports \
  --test command_candidate_fields --test command_line_edges --test command_selection_edges --test command_native_words \
  --test command_platform_keys --test command_number_dispatch --test commands_projected_lines --test workspace_boundaries
cargo test --offline --locked -p codemirror-commands -p codemirror-history -p codemirror-state --all-targets
```

On Linux, `cargo test --offline --locked -p codemirror-parity-tests --test command_number_dispatch -- --include-ignored` also runs the private X11 signed-key test. It requires `wish`, `xvfb-run`, a C compiler, X11 development headers, and `libXtst.so.6`. The test starts its own display and does not inject keys on the user's desktop.

Strip the `WPF ` prefix from the native result lines to compare against `wpf.jsonl`. The live test never reads `wpf.jsonl`. A second capture reproduced all 11 records. The inventory test also runs without WPF.

**Host boundary:** these measurements concern arranged inline text, a replacement and a point widget in a WPF host. They do not test another renderer's line breaking, every bidi embedding, Unicode cluster, font or fallback dictionary, block widgets, interactive unfolding, unmounted viewports, physical Tab focus traversal, full-line background fill or cross-platform pixel identity. The host must keep its layout current. The command cannot detect a stale layout of the same document length from offsets alone.
