# Mounted view layout and input

This fixture mounts the library in `crates/view/native`, not a probe implementation of the editor. It uses `@codemirror/view` **6.44.0**, the version in `docs/codemirror-upstream.json`. `driver.mjs` checks Chrome for Testing **159.0.8154.6** and compares the actual module namespace to the manifest and all **51 runtime exports** in `exports.json`. Each inventory entry records evidence and remaining work. A matching export name is not a behavior test.

## Editor path

`NativeEditor::new` accepts a stock UTF-16 `EditorView` and text style. Mount the resulting GPUI entity in a container that supplies the editor width and height. Supply direct widget/replace decorations through the `DECORATIONS` facet. The fixture uses `DECORATIONS.from_field_value` so accepted edits and undo run the actual decoration field. Register keyboard commands with `keymap_input` and `NativeCommand`. The surface does not install history implicitly.

The surface calls `plan_display`. Parley 0.12.0 shapes rendered paragraphs with inline boxes, wraps them to the element width, and reports visual clusters. The surface keeps a height index for all display blocks, but emits glyphs and visual cells only near the viewport and at explicit reveal endpoints. Outside that window `line_block_at` can return an estimate; `coords_for_char` does not return an estimated glyph box. Skrifa supplies the outlines of those same glyphs and faces to GPUI 0.1.13. The shaper keeps unchanged paragraph layouts at the same block index. Scrolling reuses the measured frame until it exposes a gap. A width change invalidates height samples. A text or decoration-provider change invalidates the display index. A mounted widget has its own UI state; a shape cache entry does not own that state. GPUI paints selection layers, glyphs, and widget bodies under the editor clip. A raw isolated surrogate paints as U+FFFD without changing its source range.

`EditorView::place_content` checks state identity. `coords_at_pos`, `coords_for_char`, `pos_at_coords`, and `pos_and_side_at_coords` use client coordinates. `line_block_at` and `line_block_at_height` return logical lines and their measured parts in document coordinates. `document_top` accounts for the editor origin and scroll. Dispatch, state replacement, and a changed layout report invalidate the placement. The platform text handler uses the same measurements and UTF-16 selection. Dead-key composition uses accepted composition transactions; ordinary input uses the installed input handlers.

## Replay on Linux

From the repository root, supply the archive directory used by the existing browser fixtures and the full Chrome executable (not `chrome-headless-shell`):

```sh
s=crates/parity-tests/host-probes/x11/view-layout
mkdir -p target/view-layout
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs \
  "$archives" "$chrome" @codemirror/commands "$s/browser.mjs" "$s/driver.mjs" \
  > target/view-layout/browser.txt
diff -u "$s/browser.txt" target/view-layout/browser.txt
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs \
  "$archives" "$chrome" @codemirror/view "$s/windowed.mjs" "$s/windowed-driver.mjs" \
  > target/view-layout/windowed-browser.txt
diff -u "$s/windowed.txt" target/view-layout/windowed-browser.txt
CARGO_TARGET_DIR="$warm_gpui_target" bash "$s/replay.sh"
```

The native replay requires the system fonts DejaVu Sans Mono and DejaVu Sans (font version 155320 in the capture), the X11 development library, XTest, `setxkbmap`, `xwininfo`, Xvfb and a GPUI graphics backend. It creates a private X server and uses the US international layout. The windowed case also needs `dbus-run-session`, `gdbus`, and the AT-SPI registry. That case checks the address of its private accessibility bus before it inspects any nodes. It never sends input to the desktop. Set `CARGO_TARGET_DIR` to an existing absolute Linux build cache to reuse GPUI. The default is `target/view-layout/build`; debug information is disabled. `native.txt`, `native.log` and `build.log` stay in `target/view-layout`.

```sh
cargo test --locked -p codemirror-view --all-targets
export CARGO_TARGET_DIR="$warm_gpui_target" LIBRARY_PATH="$PWD/target/view-layout/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
CARGO_PROFILE_TEST_DEBUG=0 cargo test --locked --manifest-path crates/view/native/Cargo.toml --lib
env -u WAYLAND_DISPLAY xvfb-run -a cargo test --locked \
  --manifest-path crates/view/native/Cargo.toml --test mounted -- --ignored
```

The native library tests use real shaping without a window. They check retained and invalidated paragraphs, a moved replacement, an isolated surrogate and the refinement of a virtual block from 12 to 61 pixels. The public integration test in `crates/view/native/tests/mounted.rs` mounts the editor without the probe. It uses a compartment, direct replacement decorations, `draw_selection`, and the GPUI input handler. It checks marked and committed text, a host update and drop on reconfiguration, and a selection inside a surrogate pair. `crates/view/tests/measured_content.rs` checks stale state, invalid rows, scroll translation, bidi/wrap affinity and rejected placements.

## Results and limits

- Both engines wrap at UTF-16 positions **7** and **16**. The second logical line (`19..25`) contains a block widget and a text block, starts at **72 px**, and measures **44 px**. Content height is **212 px**.
- `verify.mjs` compares all 18 character cells on the mixed paragraph across three visual rows. It compares the horizontal edges **without rounding** and the rounded vertical edges. The earlier difference was a character-box edge, not a caret mismatch: Parley placed it at 53.4921875 px. Enclosing glyph advances on Chromium's 1/64 px layout grid and placing consecutive shaped fragments on that grid gives **53.5 px** in both hosts. The same 12 caret rectangles match after rounding. The comparison has no pixel tolerance.
- Chromium reads its compositor screenshot. An independent X client reads GPUI pixels and sends XTEST events at native query coordinates. Both show the inline widget, block widget, text ink and caret. Dragging from the first character into the RTL run selects `0..5`. The selected RTL glyph and the unselected gap have different backgrounds in both windows.
- Chromium uses CDP composition input. X11 uses physical dead-acute and `e` key events. Both replace the selection, report the preedit and commit, then restore the document and head 5 with one Ctrl-Z. After undo, the removed inline widget stays absent and the surviving block still paints. A configured `keydown` handler rejects `q`. A wheel event translates coordinates. A stock end-aligned reveal brings EOF into view; a fresh hit returns EOF.
- `windowed.txt` compares a 480-line editor. A distant row has no measured character box or widget body until revealed. Inserting three lines above the viewport moves the scroll offset by **72 px**, with no movement of the observed row. Adding and removing a 61 px estimated block outside the measured area without editing the text does *not* change the scroll offset in this control: the row moves by +61 and −61 px. The native fixture fails if this block requests a physical measurement.
- A named inline button receives a real click without moving the selection. An equal description keeps its host. A changed description updates it without a second mount. Scrolling away and back drops and remounts it; removing the decoration drops it again. Chromium's AX tree and AT-SPI expose the same sequence of button names and absences. The X11 client checks the actual green pixel before clicking.
- The mounted multiline text input exposes measured text in logical order. The small text case contains an astral character, Hebrew, a line break and a lone high surrogate. Chromium and AT-SPI report the same normalized value, role, focus, editability and selection. External `Text.SetSelection(0,3,6)` crosses the line break and updates UTF-16 units `4..7`; the document still contains `0xD800`.
- This remains an opt-in native surface. The index is flat, and a window rebuild still walks block metadata. It does not split very long paragraphs into horizontal gaps, implement large-coordinate compression or anchor ancestor scrollers. More acceptance work includes viewport sizing and dynamic widget remeasurement, arbitrary mark/line styling and gutters, widget-specific coordinate/event overrides, configured bidi isolation and complete visual motion. These controls do not establish full-frame raster parity.
- Accessibility evidence covers the mounted button and the multiline text/selection route, not announcement delivery, all dynamic relations, text navigation granularity or every virtualized selection. External IME candidate windows, mobile/EditContext, text drag-and-drop, touch and clipboard remain outside these controls. Separate X11 probes are evidence only for their own surfaces.
