#!/usr/bin/env bash
# From the workspace root. Use an external target directory and WSL scratch.
set -euo pipefail
: "${CARGO_TARGET_DIR:?set an absolute external target directory}"
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
fixtures=$(cd "$(dirname "$0")" && pwd -P)
repo=$(cd "$fixtures/../../../.." && pwd -P)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
cd "$repo"
uv run python scripts/package_crate.py package --offline --locked
version=$(uv run python -c 'import tomllib;print(tomllib.load(open("crates/codemirror/Cargo.toml","rb"))["package"]["version"])')
tar -xf "$CARGO_TARGET_DIR/package/codemirror-rs-$version.crate" -C "$work"
cd "$work"
mkdir -p consumer/src consumer/link
cp "$fixtures"/{installed.rs,installed_lexer.jsonl} consumer/src/
cp "$fixtures/installed_gpui.rs" consumer/src/main.rs
cd consumer
printf '%s\n' '[package]' 'name="legacy-host-consumer"' 'version="0.0.0"' 'edition="2024"' '[dependencies]' "codemirror-rs={path=\"../codemirror-rs-$version\"}" 'serde_json="1"' 'gpui={package="gpui-fast",version="=0.1.13",default-features=false}' 'gpui-platform={package="gpui-fast-platform",version="=0.1.13",default-features=false,features=["x11"]}' '[profile.dev]' 'debug=0' > Cargo.toml
cp "../codemirror-rs-$version/Cargo.lock" .
for lib in libxkbcommon libxkbcommon-x11; do
    if ! test -f "$(cc -print-file-name="$lib.so")"; then ln -s "$(cc -print-file-name="$lib.so.0")" "link/$lib.so"; fi
done
export LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
# May reuse compiled GPUI dependencies; never reuse a workspace consumer binary.
export CARGO_TARGET_DIR=${GPUI_TARGET_DIR:-$CARGO_TARGET_DIR}
cargo build --offline
for mode in python sticky sticky-chunk clike asn1 css xml sql simple skip; do
    env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX' \
        timeout 25s "$CARGO_TARGET_DIR/debug/legacy-host-consumer" "$mode" > "$work/$mode.log"
    grep -Fx 'installed-lexer=passed' "$work/$mode.log"
done
