# One Dark shared highlight paint order

The first five rows cover a shared Document and an independent ShadowRoot. The other 25 rows are controls captured in fresh iframe documents. Packages come from [the pin manifest](../../../../docs/codemirror-upstream.json), including One Dark 6.1.3 and `style-mod` 4.1.5.

`EditorView` reverses its style-module facet before mounting. The `style-mod` mount cursor can pass retained modules, insert new ones, or move an existing one past the cursor. Process every registration: removing repeats before mounting can leave an unmentioned module at the wrong rank. An edit or a reconfiguration with the same ordered module list does not remount. Installing or removing `oneDarkTheme` changes that list even when the highlight definitions are unchanged. Closing an editor does not remove styles from the root.

The native replay uses installed layers from `theme_one_dark::highlight_configuration`. It mounts them when an editor joins the root and calls `update_highlight_root` after each editor update. It passes the current editor's tags, scope, and appearance to `HighlightPaintRoot`. It checks foreground, italic, and bold where recorded. The stable browser classes in the witness show that a peer changes paint without changing the first editor's class list. Rust does not emit those classes. A separate native test checks local host-resolved overlays, which have no mounted module identity.

This replay covers typed syntax paint, not arbitrary CSS, selector matching, browser stylesheet sharing between multiple ShadowRoots, layout, or renderer output.

## Replay

The native replay needs only the checked-in JSONL file. Run from the repository root:

```sh
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 cargo test --locked --offline \
    -p codemirror-parity-tests --test theme_one_dark_shared_root
```

To recapture, supply the pinned archives and a headless Chromium executable. The runner verifies the package digests and serves the fixture on loopback.

```sh
fixtures=crates/parity-tests/tests/fixtures
scratch=$(mktemp -d)
node "$fixtures/capture_browser_fixture.mjs" /path/to/pinned-archives /path/to/chromium \
    '@codemirror/theme-one-dark,@codemirror/lang-javascript' \
    "$fixtures/one_dark_shared_root_browser.mjs" > "$scratch/replay.jsonl"
cmp "$fixtures/one_dark_shared_root_browser.jsonl" "$scratch/replay.jsonl"
```
