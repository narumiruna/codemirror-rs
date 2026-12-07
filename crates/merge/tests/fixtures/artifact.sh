#!/usr/bin/env bash
# Exercise the public Rust paths from the distributable .crate, not workspace aliases.
set -euo pipefail
cd -- "$(dirname -- "$0")/../../../.."
repo=$PWD
CARGO_TARGET_DIR=$(realpath -m "${CARGO_TARGET_DIR:-$PWD/target}")
export CARGO_TARGET_DIR
uv run --no-project python scripts/package_crate.py package --locked --offline
version=$(uv run --no-project python -c 'import tomllib; print(tomllib.load(open("crates/codemirror/Cargo.toml", "rb"))["package"]["version"])')
scratch=$(mktemp -d); trap 'rm -rf -- "$scratch"' EXIT
cd "$scratch"
tar -xf "$CARGO_TARGET_DIR/package/codemirror-rs-$version.crate"
mkdir -p consumer/tests/fixtures; cd consumer
printf '[package]\nname="merge-consumer"\nversion="0.0.0"\nedition="2024"\n[dependencies]\ncodemirror-rs={path="../codemirror-rs-%s"}\nserde_json="1"\n' "$version" > Cargo.toml
cp "../codemirror-rs-$version/Cargo.lock" .
for file in frame_delivery.rs fixtures/frame_copy.rs; do
    sed -e 's/codemirror_merge::/codemirror_rs::merge::/g' -e 's/codemirror_state::/codemirror_rs::/g' -e 's/codemirror_view::view::utf16/codemirror_rs::utf16::view/g' "$repo/crates/merge/tests/$file" > "tests/$file"
done
cp "$repo/crates/merge/tests/fixtures/live_merge.tsv" tests/fixtures/
cp "$repo/crates/merge/tests/fixtures/artifact_exports.rs" tests/
cargo test --offline --test artifact_exports --test frame_delivery
