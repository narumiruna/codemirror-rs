# One Dark Diagnostics row paint

The browser fixture uses `@codemirror/theme-one-dark` 6.1.3 and its pinned dependencies. `capture_browser_fixture.mjs` calls `pinned_modules.mjs` to verify each npm archive against the SHA-512 pin before loading it. The recorded browser is Chrome 158.0.8127.89 on macOS.

The fixture opens a real Diagnostics panel with two actionable rows. Before this port, the native theme supplied paint for the outer panel and for the active diagnostic range in the editor, but not for the list options. The browser shows a selected option's own `#ddd` fill in light appearance and `#2e343e` in dark appearance, including One Dark. If the list itself has focus, the selected option uses the platform's `Highlight` and `HighlightText` colors instead. Focus on the option's action button does not trigger that rule. Only the selected option underlines its action access key. Unselected options keep the parent's text color and a transparent fill.

The native test replays 11 steps and compares both options in each step. It uses the native active descendant to identify the selected option. It passes the independently measured system colors to `lint_panel_row_style` only when the list has focus. The query returns paint values. The host still tracks list focus, draws the rows, and renders action buttons. This test does not measure native pixels, list layout, or other stock Diagnostics styles.

From the repository root, set `chrome` to the headless-capable Chrome executable. Set `archives` to a local directory of pinned npm archives, or to an empty directory to allow verified downloads. If running under WSL, use headless Chrome without a Wayland flag. The file comparison uses the recorded platform colors, so those values can differ on other systems.

```sh
set -eu
fx=crates/parity-tests/tests/fixtures
name=one_dark_lint_panel_row_browser
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
node "$fx/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/theme-one-dark,@codemirror/lint "$fx/$name.mjs" > "$scratch/rows.jsonl"
cmp "$fx/$name.jsonl" "$scratch/rows.jsonl"
cargo test --locked -p codemirror-parity-tests --test one_dark_lint_panel_row
```

The broader [One Dark parity test](../theme_one_dark.rs) checks the palette, view theme selectors, highlight rules, and combined installation. The [stock paint replay](one_dark_stock_paint_browser.md) checks the two extensions alone and together with stock view and Markdown projections. These checks do not establish full port parity. The native theme does not model arbitrary CSS selectors or inherited text decoration from ancestor elements, and stock styles beyond the tested native roles still need comparison.
