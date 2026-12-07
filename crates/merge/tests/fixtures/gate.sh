#!/usr/bin/env bash
# Full Linux gate. Run in a stable source snapshot; build outputs need not be copied.
set -euo pipefail
archives=$(realpath "${1:?supply the pinned archive directory}")
chrome=$(realpath "${2:?supply Chrome for Testing 157.0.8103.50}")
gpui=$(realpath "${3:?supply the native GPUI build directory}")
cd -- "$(dirname -- "$0")/../../../.."
probes=crates/merge/tests/fixtures
fixtures=crates/parity-tests/tests/fixtures
scratch=$(mktemp -d); trap 'rm -rf -- "$scratch"' EXIT
[[ $("$chrome" --version | awk '{print $NF}') == '157.0.8103.50' ]]
node "$probes/package_entry.mjs" "$archives"
node "$probes/raw_numbers.mjs" "$archives" > "$scratch/numbers"
diff -u "$probes/raw_numbers.jsonl" "$scratch/numbers"
node "$fixtures/capture_browser_fixture.mjs" "$archives" "$chrome" \
    @codemirror/merge,@codemirror/lang-json,@codemirror/theme-one-dark \
    "$probes/live_merge.mjs" "$fixtures/capture_static_browser_driver.mjs" > "$scratch/live"
diff -u "$probes/live_merge.tsv" "$scratch/live"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
cargo fmt -p codemirror-merge -- --check
cargo clippy --locked -p codemirror-merge --all-targets -- -D warnings
cargo test --locked -p codemirror-merge --all-targets
cargo test --locked -p codemirror-parity-tests --test 'merge*'
bash "$probes/gpui/replay.sh" "$gpui"
bash "$probes/artifact.sh"
