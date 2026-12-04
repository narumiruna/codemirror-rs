# One Dark: selected Find fill in a shared root

The browser opens Find on `one one` and measures the selected and ordinary
marks. Both editors share the same stock One Dark theme and the same host rule
for the selected mark, but install them in opposite orders. Mounting the peer
recolors the first editor's selected mark without changing its state. Closing
the peer retains the new order. A shadow root stays separate. Remounting the
first editor's rules can restore its fill but does not apply the host rule to
an editor that did not install it.

The Rust test checks the native marks and the resolved colors, not rendered
pixels. The selected fill has its own specificity. The ordinary fill and the
1 px outline do not change in this replay; the outline still uses local order.

Run the native replay from the repository root:

```sh
cargo test --locked --offline -p codemirror-parity-tests --test theme_one_dark_find_selected_root
```

To regenerate the browser records, use the local npm archives pinned by
`docs/codemirror-upstream.json`, Node.js 22.14 or later, and Chromium:

```sh
fixtures=crates/parity-tests/tests/fixtures
node "$fixtures/capture_browser_fixture.mjs" /path/to/pinned-archives \
  /path/to/chromium @codemirror/theme-one-dark,@codemirror/search \
  "$fixtures/one_dark_find_selected_root.mjs" > /tmp/one_dark_find_selected_root.jsonl
diff -u "$fixtures/one_dark_find_selected_root.jsonl" /tmp/one_dark_find_selected_root.jsonl
```
