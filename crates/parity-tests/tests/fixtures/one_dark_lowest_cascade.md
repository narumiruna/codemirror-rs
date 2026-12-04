# One Dark: lowest-precedence stock paint

Replay the checked-in capture from the repository root:

```sh
cargo test --locked --offline -p codemirror-parity-tests --test theme_one_dark_lowest_cascade
```

To regenerate and compare the capture on macOS, use Node.js 22.14 or later
(for `findPackageJSON`), Chrome, and the complete local archive set listed in
`docs/codemirror-upstream.json`:

```sh
fixtures=crates/parity-tests/tests/fixtures
scratch=$(mktemp -d)
node "$fixtures/capture_one_dark_lowest.mjs" /path/to/pinned-archives \
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' > "$scratch/lowest.jsonl"
diff -u "$fixtures/one_dark_lowest_cascade.jsonl" "$scratch/lowest.jsonl"
```

The runner verifies SHA-512 before extracting each imported package. It uses
local file URLs, a temporary Chrome profile, headless mode, and a macOS sandbox
that denies non-local network access. The first 15 records reproduce the
original `lowest.jsonl` audit. Later records use fresh documents to isolate
installed styles from style-mod's retained rules.

The browser uses real fold, Find, selection-match, tooltip, and completion
roles for the main reconfiguration witness. It temporarily adds the disabled
completion class to measure its rule. The extra cases use inert elements to
probe CSS before a feature creates a role. In particular, importing Search
and installing selection matching do not install the Find base rule. Opening
Find lazily installs the rule, including when it later ties a host rule.

The Rust replay checks native paint, not host pixels. Without the feature,
the native paint helpers still supply stock defaults to hosts that draw their
own roles. The replay does not check browser geometry, async completion timing,
mark nesting, arbitrary CSS, or retained styles across editor instances.
