# JSON folds in Markdown fences

The replay checks that stock JSON offers array and object folds inside plain and quoted Markdown fences. A configured JSON parser changes the array fold without changing the object or host fold. The fixture checks original UTF-8 byte ranges before and after an edit that changes byte length. The Rust test also checks a retained snapshot.

From the repository root, with the pinned archives available locally:

```sh
lane=$(mktemp -d "$HOME/.cache/codemirror-json-folds.XXXXXX")
mkdir "$lane/tmp" "$lane/deny"
printf '#!/bin/sh\nexit 97\n' > "$lane/deny/curl"
chmod +x "$lane/deny/curl"
archives=/tmp/codemirror-rs-goal-checks/offline-pins/archives
chrome="$HOME/.cache/ms-playwright/chromium-1255/chrome-linux64/chrome"
fixtures=crates/parity-tests/tests/fixtures
PATH="$lane/deny:$PATH" TMPDIR="$lane/tmp" node "$fixtures/capture_browser_fixture.mjs" \
    "$archives" "$chrome" @codemirror/lang-json,@codemirror/lang-markdown \
    "$fixtures/markdown_json_folds_browser.mjs" > "$lane/replay.jsonl"
diff -u "$fixtures/markdown_json_folds_browser.jsonl" "$lane/replay.jsonl"
TMPDIR="$lane/tmp" CARGO_BUILD_JOBS=3 cargo test --offline --locked \
    -p codemirror-parity-tests --test markdown_json_folds
```

The capture script runs Chromium headless without Wayland flags. It verifies the SHA-512 digest of each archive it loads. The `curl` stub makes a missing archive fail without issuing a download.
