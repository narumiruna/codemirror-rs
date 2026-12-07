#!/usr/bin/env bash
# Run from the scratch directory populated by ../replay.sh --build-only.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
cc -Wall -Wextra -Werror "$here/input.c" -o lint-review-input -lX11 -l:libXtst.so.6
env -u WAYLAND_DISPLAY LANG=C.UTF-8 LC_ALL=C.UTF-8 \
    xvfb-run -a -s '-screen 0 1024x768x24 +extension GLX +extension XTEST' \
    bash -s -- "$here/browser.txt" "$here/counterexamples.txt" <<'PRIVATE_X11'
set -euo pipefail
timeout 25s ./target/debug/lint-review >lint-review.log 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || :' EXIT
for i in {1..80}; do
    id=$(xwininfo -name 'codemirror-rs lint review' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -n $id ]] && break
    sleep .1
done
[[ -n $id ]] && ./lint-review-input "$id" && wait "$app" || { tail -40 lint-review.log; exit 1; }
diff -u <(tr -d '\r' <"$1") <(grep '^review ' lint-review.log)
for mode in panel button remount hover; do
    args=()
    if [[ $mode == hover ]]; then args+=(--hover-read-only); fi
    if [[ $mode == remount ]]; then args+=(--remount-button); fi
    timeout 25s ./target/debug/lint-live "${args[@]}" >"lint-live-$mode.log" 2>&1 &
    app=$!
    id=
    for i in {1..80}; do
        id=$(xwininfo -name 'codemirror-rs lint live' 2>/dev/null | awk '/Window id:/{print $4}') || :
        [[ -n $id ]] && break
        sleep .1
    done
    [[ -n $id ]] && ./lint-review-input "$id" "$mode" && wait "$app" || { tail -40 "lint-live-$mode.log"; exit 1; }
    if [[ $mode == hover ]]; then grep -qx 'backspace=0 doc=abc!' lint-live-hover.log; fi
    if [[ $mode == remount ]]; then
        diff -u <(tr -d '\r' <"${2%/*}/button-remount.txt") <(grep -E '^(action |after |selection=)' lint-live-remount.log)
    elif [[ $mode == button ]]; then
        diff -u <(tr -d '\r' <"${2%/*}/panel-button.txt") <(grep -E '^(source |action |after |selection=)' "lint-live-$mode.log")
    else
        diff -u <(tr -d '\r' <"$2") <(grep -E '^(source |action |after )' "lint-live-$mode.log")
    fi
done
timeout 25s ./target/debug/codemirror-native-gpui-probe --lint-overlap >lint-overlap.log 2>&1 &
app=$!
for i in {1..80}; do
    id=$(xwininfo -name 'codemirror-rs native probe' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -n $id ]] && break
    sleep .1
done
[[ -n $id ]] && ./lint-review-input "$id" overlap && wait "$app" || { tail -40 lint-overlap.log; exit 1; }
grep -q 'hover=first,second' lint-overlap.log
grep -qx 'body-action row=1 button=0 doc=a猫b céd' lint-overlap.log
PRIVATE_X11
bash "$here/scroll.sh"
bash "$here/retained.sh"
