#!/usr/bin/env bash
# Run from the X11 build scratch after building its theme binary.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
cc -Wall -Wextra -Werror "$here/pixels.c" -o theme-pixels -lX11 -l:libXtst.so.6
env -u WAYLAND_DISPLAY LANG=C.UTF-8 LC_ALL=C.UTF-8 \
    xvfb-run -a -s '-screen 0 1024x768x24 +extension GLX +extension XTEST' \
    bash -s -- "$here/browser.txt" <<'PRIVATE_X11'
set -euo pipefail
timeout 35s ./target/debug/theme >native-theme.log 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || :' EXIT
for i in {1..80}; do
    id=$(xwininfo -name 'codemirror-rs theme probe' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -n $id ]] && break
    sleep .1
done
[[ -n $id ]] && ./theme-pixels "$id" >native-theme.txt && wait "$app" || { tail -40 native-theme.log; exit 1; }
tr -d '\r' <"$1" >reference-theme.txt
diff -u reference-theme.txt native-theme.txt
PRIVATE_X11
