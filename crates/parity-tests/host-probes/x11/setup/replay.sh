#!/usr/bin/env bash
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
expected=$here/browser.txt
if [[ ${1:-} == --go ]]; then expected=$here/../go/browser.txt; fi
if [[ ${1:-} == --go-mounted ]]; then expected=$here/../go/browser-mounted.txt; fi
cc -Wall -Wextra -Werror "$here/drive.c" -o setup-drive -lX11 -l:libXtst.so.6
env -u WAYLAND_DISPLAY LANG=C.UTF-8 LC_ALL=C.UTF-8 \
    xvfb-run -a -s '-screen 0 1024x768x24 +extension GLX +extension XTEST' \
    bash -s -- "$expected" "$@" <<'PRIVATE_X11'
set -euo pipefail
setxkbmap -layout us
timeout 35s ./target/debug/setup "${@:2}" >native-setup.log 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || :' EXIT
for i in {1..80}; do
    id=$(xwininfo -name 'codemirror-rs setup probe' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -n $id ]] && break
    sleep .1
done
[[ -n $id ]] && ./setup-drive "$id" "${@:2}" >setup-pixels.txt && wait "$app" || { tail -40 native-setup.log; exit 1; }
# The X client supplies the action name and presented pixels. The editor supplies
# only observed state, provider calls, and accepted transactions at that checkpoint.
awk 'NR==FNR {if(sub(/^state \[/,"")) states[++n]=$0; next}
     {print "[\"" $1 "\"," states[++i]; sub(/^[^ ]+ /,""); print}
     END {if(i!=n || !i) exit 1}' native-setup.log setup-pixels.txt >native-setup.txt
diff -u <(tr -d '\r' <"$1") native-setup.txt
PRIVATE_X11
