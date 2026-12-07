#!/usr/bin/env bash
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd -- "$here/../../../../.." && pwd -P)
out="$repo/target/view-layout"
mkdir -p "$out"
CARGO_TARGET_DIR=$(realpath -m -- "${CARGO_TARGET_DIR:-$out/build}")
export CARGO_TARGET_DIR CARGO_PROFILE_DEV_DEBUG=0
mkdir -p "$out/link"
for lib in libxkbcommon libxkbcommon-x11; do
    if [[ ! -f $(cc -print-file-name="$lib.so") ]]; then
        file=$(cc -print-file-name="$lib.so.0"); test -f "$file"; ln -sf "$file" "$out/link/$lib.so"
    fi
done
export LIBRARY_PATH="$out/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
cargo build --locked --manifest-path "$repo/crates/view/native/Cargo.toml" --example view-layout >"$out/build.log" 2>&1
cc -Wall -Wextra -Werror "$here/drive.c" -o "$out/drive" -lX11 -l:libXtst.so.6
cd "$out"
env -u WAYLAND_DISPLAY LANG=C.UTF-8 LC_ALL=C.UTF-8 xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX +extension XTEST' bash -s -- "$CARGO_TARGET_DIR/debug/examples/view-layout" <<'PRIVATE_X11'
set -euo pipefail
setxkbmap -layout us -variant intl
timeout 30s "$1" >native.log 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || :' EXIT
id=
for _ in {1..70}; do
    id=$(xwininfo -name 'codemirror-rs shaped view' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -n $id ]] && break
    sleep .1
done
[[ -n $id ]] || { tail -25 native.log; exit 1; }
wait_for(){ for _ in {1..60}; do grep -q "^$1" native.log && return; sleep .05; done; tail -25 native.log; return 1; }
key(){ ./drive "$id" key "$1"; }
sleep .2; key F1; wait_for 'points '
read -r _ x y dx dy selected gap band < <(grep '^points ' native.log)
grep -E '^(blocks|rows|cells|carets|geometry) ' native.log >native.txt
./drive "$id" initial >>native.txt
./drive "$id" drag "$x" "$y" "$dx" "$dy"; key F2; wait_for 'drag '
grep '^drag ' native.log >>native.txt
./drive "$id" selection "$selected" "$gap" "$band" >>native.txt
key dead_acute; wait_for 'preedit ';key e;wait_for 'commit '
./drive "$id" undo;wait_for 'undo '
grep -E '^(preedit|commit|undo) ' native.log >>native.txt
./drive "$id" reflow >>native.txt
key q;key F6;wait_for 'blocked ';grep '^blocked ' native.log >>native.txt
./drive "$id" wheel; key F3;wait_for 'wheel ';key F4;sleep .15;key F5;wait_for 'reveal '
grep -E '^(wheel|reveal) ' native.log >>native.txt
key F12;wait "$app"
PRIVATE_X11
node "$here/verify.mjs" "$here/browser.txt" native.txt
bash "$here/windowed.sh" "$CARGO_TARGET_DIR/debug/examples/view-layout"
