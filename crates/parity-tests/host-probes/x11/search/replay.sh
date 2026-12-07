#!/usr/bin/env bash
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
install -Dm644 "$here/scroll-view.rs" src/bin/search-scroll-view.rs
LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}" CARGO_TARGET_DIR="$PWD/target" \
    cargo build --locked --offline --bin search-scroll-view
LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}" CARGO_TARGET_DIR="$PWD/target" \
    cargo build --locked --offline --manifest-path "$here/../../../../view/native/Cargo.toml" --example search-standard
cc -Wall -Wextra -Werror "$here/input.c" -o search-input -lX11 -l:libXtst.so.6
runtime=$(mktemp -d "$PWD/search-atspi.XXXXXX")
trap 'rm -rf -- "$runtime"' EXIT
env -u WAYLAND_DISPLAY -u AT_SPI_BUS_ADDRESS XDG_RUNTIME_DIR="$runtime" LANG=C.UTF-8 LC_ALL=C.UTF-8 \
    dbus-run-session -- xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX +extension XTEST' \
    bash -s -- "$here" <<'PRIVATE_SEARCH'
set -euo pipefail
address=$(gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.a11y.Bus.GetAddress)
IFS="'" read -r _ AT_SPI_BUS_ADDRESS _ <<< "$address"
[[ $AT_SPI_BUS_ADDRESS == "unix:path=$XDG_RUNTIME_DIR/at-spi/"* ]]
export AT_SPI_BUS_ADDRESS
gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>' >/dev/null
setxkbmap -layout us
timeout 35s ./target/debug/search >native-search.log 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || :' EXIT
for i in {1..60}; do
    id=$(xwininfo -name 'codemirror-rs Search' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -n $id ]] && break
    sleep .1
done
[[ -n $id ]] && node "$1/driver.mjs" "$id" && wait "$app" || { tail -30 native-search.log; exit 1; }

timeout 35s ./target/debug/examples/search-standard >native-standard.log 2>&1 &
app=$!
id=
for i in {1..60}; do
    id=$(xwininfo -name 'codemirror-rs stock Search' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -n $id ]] && break
    sleep .1
done
[[ -n $id ]] && node "$1/driver.mjs" "$id" standard && wait "$app" || { tail -30 native-standard.log; exit 1; }

for model in bytes units; do
    log=native-scroll-$model.log
    timeout 25s ./target/debug/search-scroll-view "$model" >"$log" 2>&1 &
    app=$!
    id=
    for i in {1..60}; do
        id=$(xwininfo -name 'codemirror-rs Search Views' 2>/dev/null | awk '/Window id:/{print $4}') || :
        [[ -n $id ]] && break
        sleep .1
    done
    [[ -n $id ]] && node "$1/driver.mjs" "$id" views && wait "$app" || { tail -30 "$log"; exit 1; }
    awk '/^reveal=/ {sub(/^reveal=/, ""); print}' "$log" >"native-scroll-$model.txt"
    diff -u "$1/scroll-view.txt" "native-scroll-$model.txt"
    printf 'Search %s: both focus orders produced the pinned range and reveal strategy.\n' "$model"
done
PRIVATE_SEARCH
