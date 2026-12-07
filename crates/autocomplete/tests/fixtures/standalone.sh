#!/usr/bin/env bash
# Build the distributable bundle. Test a consumer outside the workspace against its extracted contents.
set -euo pipefail
: "${CARGO_TARGET_DIR:?set an absolute target directory outside the workspace}"
repo=$(cd "$(dirname "$0")/../../../.." && pwd -P)
cd "$repo"
uv run python scripts/package_crate.py package --offline --locked
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
version=$(uv run python -c 'import tomllib; print(tomllib.load(open("crates/codemirror/Cargo.toml", "rb"))["package"]["version"])')
tar -C "$work" -xf "$CARGO_TARGET_DIR/package/codemirror-rs-$version.crate"
mkdir -p "$work/consumer/tests/fixtures"
cd "$work/consumer"
printf '[package]\nname="completion-consumer"\nversion="0.0.0"\nedition="2024"\n[dependencies]\ncodemirror-rs={path="../codemirror-rs-%s"}\n' "$version" >Cargo.toml
sed -e 's/codemirror_autocomplete::autocomplete/codemirror_rs::autocomplete/' -e 's/codemirror_state::utf16/codemirror_rs::utf16/' -e 's/codemirror_view::view::utf16/codemirror_rs::utf16::view/' "$repo/crates/autocomplete/tests/historical_state.rs" >tests/history.rs
cp "$repo/crates/autocomplete/tests/fixtures/"{historical_state,key_order}.txt tests/fixtures/
cp "$repo/crates/autocomplete/tests/fixtures/standalone_keymap.rs" tests/order.rs
cp "../codemirror-rs-$version/Cargo.lock" .
cargo test --offline --tests
