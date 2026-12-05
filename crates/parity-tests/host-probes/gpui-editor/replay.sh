#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 ]]; then
    printf 'Usage: bash %s <GPUI Editor checkout> <unpacked codemirror-rs package>\n' "$0" >&2
    exit 2
fi
if [[ $(uname -s) != Darwin ]]; then
    printf 'This probe requires macOS.\n' >&2
    exit 2
fi

probe=$(cd "$(dirname "$0")" && pwd -P)
checkout=$(cd "$1" && pwd -P)
package=$(cd "$2" && pwd -P)
if [[ ! -f "$package/Cargo.toml" ]]; then
    printf 'Missing package manifest: %s/Cargo.toml\n' "$package" >&2
    exit 2
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/codemirror-gpui-probe.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/host"
ln -s "$package" "$work/codemirror-rs"

git -C "$checkout" archive 7560c24311c3e999ae261a8125758d819bd03a2f | tar -xf - -C "$work/host"
cd "$work/host"
git apply --unidiff-zero "$probe/adapter.patch"
export CARGO_TARGET_DIR="$work/target"
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false cargo check --offline -p gpui-editor --all-targets
CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_TEST_INCREMENTAL=false cargo test --offline --locked -p gpui-editor --lib
