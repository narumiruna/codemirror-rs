#!/usr/bin/env bash
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
: "${CARGO_TARGET_DIR:?set this to an existing GPUI build cache}"
CARGO_TARGET_DIR=$(realpath -m -- "$CARGO_TARGET_DIR")
export CARGO_TARGET_DIR
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
repo=$(cd "$here/../../../../.." && pwd -P)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
for lib in libxkbcommon libxkbcommon-x11; do
    if [[ ! -f $(cc -print-file-name="$lib.so") ]]; then
        file=$(cc -print-file-name="$lib.so.0"); test -f "$file"; ln -s "$file" "$work/$lib.so"
    fi
done
export LIBRARY_PATH="$work${LIBRARY_PATH:+:$LIBRARY_PATH}"
cargo build --offline --locked --manifest-path "$repo/crates/autocomplete/native/Cargo.toml" --example completion-list
cc -Wall -Wextra -Werror "$here/drive.c" -o "$work/drive" -lX11 -l:libXtst.so.6
cd "$work"
mkdir -m 700 runtime
env -u WAYLAND_DISPLAY -u AT_SPI_BUS_ADDRESS XDG_RUNTIME_DIR="$work/runtime" LANG=C.UTF-8 LC_ALL=C.UTF-8 dbus-run-session -- xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX +extension XTEST' bash -s -- "$here/browser.txt" <<'X11'
set -euo pipefail
address=$(gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.a11y.Bus.GetAddress)
IFS="'" read -r _ AT_SPI_BUS_ADDRESS _ <<< "$address"
[[ $AT_SPI_BUS_ADDRESS == "unix:path=$XDG_RUNTIME_DIR/at-spi/"* ]]; export AT_SPI_BUS_ADDRESS
gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>' >/dev/null
ax(){ node "$(dirname "$1")/ax.mjs" >>native.txt; }
setxkbmap -layout us -variant intl
timeout 45s "$CARGO_TARGET_DIR/debug/examples/completion-list" >native.log 2>&1 & app=$!
trap 'status=$?; kill "$app" 2>/dev/null || :; if [[ $status != 0 ]]; then tail -30 native.log; fi' EXIT
for _ in {1..100}; do id=$(xwininfo -name 'codemirror completion list' 2>/dev/null|awk '/Window id:/{print $4}') || :; [[ -n $id ]] && break; sleep .1; done
[[ -n $id ]] || { tail -30 native.log; exit 1; }
input(){ ./drive "$id" "$1"; sleep .12; }
n=0
sample(){ input F4; n=$((n+1)); for _ in {1..40}; do [[ $(grep -c '^snapshot' native.log) -eq $n ]] && break; sleep .05; done; [[ $(grep -c '^snapshot' native.log) -eq $n ]]; grep '^snapshot' native.log | tail -1 >>native.txt; }
sample; input start; sleep .25; sample; ./drive "$id" paint >>native.txt; ax "$1"
details(){ input F6; grep '^info ' native.log|tail -1 >>native.txt; }
input Down;sample;input Down;input Down;input F7;sample;./drive "$id" paint >>native.txt; ax "$1";details
input F9;input Return;sample;input pick;sample;details;input start;sleep .25;input period;sample;input F9;input start;sleep .25;input period;sleep .25;sample;ax "$1"
input start;sleep .25;input Down;input dead_acute;ax "$1";input e;ax "$1";input e;sleep .25;sample
input start;sleep .25;input F8;sleep .25;sample;./drive "$id" disabled >>native.txt;ax "$1"
input outside;sleep .15;sample;./drive "$id" absent >>native.txt;ax "$1";input F12;wait "$app"
diff -u <(tr -d '\r' <"$1") native.txt
for dir in ltr rtl ltr-center rtl-center; do
    timeout 30s "$CARGO_TARGET_DIR/debug/examples/completion-list" "$dir" >native.log 2>&1 & app=$!
    id=''; for _ in {1..100}; do id=$(xwininfo -name 'codemirror completion list' 2>/dev/null|awk '/Window id:/{print $4}') || :; [[ -n $id ]] && break; sleep .1; done
    [[ -n $id ]]; sleep .5; input wide; input start; sleep .4
    if [[ $dir == *-center ]]; then ./drive "$id" both >>placement.txt; else
        ./drive "$id" placement >>placement.txt
        input narrow; sleep .25; ./drive "$id" placement >>placement.txt
    fi
    input F12; wait "$app"
done
diff -u <(tr -d '\r' <"$(dirname "$1")/placement.txt") placement.txt
X11
