#!/usr/bin/env bash
# Build the normal distribution archive, then exercise its public Rust API.
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../../.." && pwd -P)
cd "$repo"
export CARGO_TARGET_DIR=$(realpath -m "${CARGO_TARGET_DIR:-target}")
uv run --no-project python scripts/package_crate.py package --offline --locked --allow-dirty
version=$(uv run --no-project python -c 'import tomllib; print(tomllib.load(open("crates/codemirror/Cargo.toml", "rb"))["package"]["version"])')
name=codemirror-rs-$version
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
tar -xzf "$CARGO_TARGET_DIR/package/$name.crate" -C "$scratch"
cd "$scratch/$name"
# Use only the fixtures and components that shipped inside the archive.
ln -s "$PWD/components/languages" "$scratch/languages"
mkdir -p tests/fixtures
cp "$repo"/crates/parity-tests/tests/{stylesheet_configured_bytes,stylesheet_worker_pool}.rs tests/
cp "$repo/crates/parity-tests/tests/fixtures/stylesheet_handoff.rs" tests/fixtures/
# Cargo normalizes the package manifest with autotests disabled.
for name in stylesheet_configured_bytes stylesheet_worker_pool; do
    printf '\n[[test]]\nname = "%s"\npath = "tests/%s.rs"\n' "$name" "$name" >> Cargo.toml
done
cargo test --offline --locked --test stylesheet_configured_bytes --test stylesheet_worker_pool
