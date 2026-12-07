#!/usr/bin/env bash
set -euo pipefail

probe=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd -- "$probe/../../../.." && pwd -P)
mode=all
case ${1:-} in
    --build-only|--replay-built|--managed-only) mode=${1#--}; shift ;;
esac
scratch=${1:-"${XDG_CACHE_HOME:-$HOME/.cache}/codemirror-native-x11"}
mkdir -p -- "$scratch"
cd -- "$scratch"
scratch=$PWD

if [[ $mode != replay-built && $mode != managed-only ]]; then
    mkdir -p -- src link
    manifest_path=${repo//\\/\\\\}
    manifest_path=${manifest_path//\"/\\\"}
    cp -- "$probe/main.rs" "$probe/layout.rs" "$probe/clipboard.rs" "$probe/find.rs" "$probe/highlights.rs" "$probe/platform_text.rs" "$probe/accessibility.rs" "$probe/bidi_row.rs" "$probe/completion_probe.rs" "$probe/lint_probe.rs" "$probe/merge_probe.rs" "$probe/lsp_hover_probe.rs" "$probe/gutter_probe.rs" "$probe/collab_probe.rs" "$probe/drag_probe.rs" "$probe/parent_probe.rs" "$probe/goto_probe.rs" "$probe/line_field.rs" "$probe/managed_probe.rs" "$probe/managed_docs.rs" src/
    cp -- "$probe/deletion_probe.rs" src/
    install -Dm644 "$probe/theme/main.rs" src/bin/theme.rs
    install -Dm644 "$probe/setup/main.rs" src/bin/setup.rs
    install -Dm644 "$probe/search/main.rs" src/bin/search.rs
    install -Dm644 "$probe/lint-review/main.rs" src/bin/lint-review.rs
    install -Dm644 "$probe/lint-review/live.rs" src/bin/lint-live.rs
    for library in libxkbcommon libxkbcommon-x11; do
        # Some systems install the runtime library without the linker name.
        if [[ ! -f $(cc -print-file-name="$library.so") ]]; then
            runtime=$(cc -print-file-name="$library.so.0")
            test -f "$runtime"
            ln -sfn -- "$runtime" "link/$library.so"
        fi
    done
    tee Cargo.toml.next >/dev/null <<TOML
[package]
name = "codemirror-native-gpui-probe"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]

[dependencies]
accesskit = "=0.24.1"
codemirror-native-lsp-docs = { path = "$manifest_path/crates/lsp-client/native" }
serde_json = "=1.0.154"
codemirror-rs = { path = "$manifest_path/crates/codemirror" }
gpui = { package = "gpui-fast", version = "=0.1.13", default-features = false }
gpui-platform = { package = "gpui-fast-platform", version = "=0.1.13", default-features = false, features = ["x11"] }

[profile.dev]
debug = 0
TOML
    if ! cmp -s Cargo.toml Cargo.toml.next; then
        mv -- Cargo.toml.next Cargo.toml
        # Keep locked GPUI transitive versions when adding a local scene dependency.
        cargo tree --offline >/dev/null
    else
        rm -- Cargo.toml.next
        if [[ ! -f Cargo.lock ]]; then cargo generate-lockfile --offline; fi
    fi
    env LIBRARY_PATH="$scratch/link${LIBRARY_PATH:+:$LIBRARY_PATH}" \
        TMPDIR="$scratch" CARGO_TARGET_DIR="$scratch/target" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-3}" \
        cargo build --offline --locked
fi
# Replay the checked-out input protocol, not an old driver from the Rust cache.
# Publish the small executable atomically in case another replay still uses it.
driver=$(mktemp ./probe-window.XXXXXX)
trap 'rm -f -- "$driver"' EXIT
cc -Wall -Wextra -Werror "$probe/probe-window.c" -o "$driver" -lX11 -l:libXtst.so.6
mv -f -- "$driver" probe-window
trap - EXIT
if [[ $mode == build-only ]]; then exit 0; fi
for binary in target/debug/codemirror-native-gpui-probe probe-window; do
    [[ -x $binary ]] || { printf 'Missing executable: %s/%s\n' "$scratch" "$binary" >&2; exit 1; }
done

if [[ $mode != managed-only ]]; then
bash "$probe/theme/replay.sh"
bash "$probe/search/replay.sh"
bash "$probe/lezer/replay.sh"
bash "$probe/setup/replay.sh"
bash "$probe/setup/replay.sh" --go
bash "$probe/parse-wake/replay.sh"
bash "$probe/lint-review/replay.sh"

# Send input only on a private X11 display. Never use the user's desktop.
env -u WAYLAND_DISPLAY xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX +extension XTEST' \
    bash -s -- "$probe/browser.txt" "$probe/browser-ime.txt" "$probe/browser-bidi.txt" "$probe/browser-completion.txt" "$probe/browser-completion-pointer.txt" "$probe/browser-lint.txt" <<'PRIVATE_X11'
set -euo pipefail
export LANG=C.UTF-8 LC_ALL=C.UTF-8
setxkbmap -layout us -variant intl
timeout 70s ./target/debug/codemirror-native-gpui-probe > native-input.log 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || :' EXIT
id=
hit=
selection=
for attempt in {1..35}; do
    sleep .1
    id=$(xwininfo -name 'codemirror-rs native probe' 2>/dev/null | awk '/Window id:/{print $4}') || :
    read -r hit selection < <(awk '/^shape / {print $2, $3; exit}' native-input.log) || :
    if [[ -n $id && -n $hit && -n $selection ]]; then break; fi
done
[[ -n $id && -n $hit && -n $selection ]] || { tail -30 native-input.log; exit 1; }
./probe-window "$id" "$hit" "$selection" | tee native-transcript.log || { tail -30 native-input.log; exit 1; }
copied=$(timeout 3s xsel --clipboard --output)
printf 'clipboard=copy value=%s\n' "$copied" | tee -a native-transcript.log
./probe-window "$id" cut
cut=$(timeout 3s xsel --clipboard --output)
printf 'clipboard=cut value=%s\n' "$cut" | tee -a native-transcript.log
printf '猫' | timeout 3s xsel --clipboard --input
./probe-window "$id" paste | tee -a native-transcript.log
read -r bidi_hit bidi_selected bidi_adjacent bidi_gap bidi_tail < <(awk '/^shape-bidi / {print $2, $3, $4, $5, $6; exit}' native-input.log) || { tail -40 native-input.log; exit 1; }
./probe-window "$id" bidi "$bidi_hit" "$bidi_selected" "$bidi_adjacent" "$bidi_gap" "$bidi_tail" | tee native-bidi.txt
./probe-window "$id" completion | tee native-completion.txt
./probe-window "$id" completion-pointer | tee native-completion-pointer.txt
./probe-window "$id" lint | tee native-lint.txt
wait "$app" || { tail -30 native-input.log; exit 1; }
awk '/^(event|style)=/ && !/ bidi$/ && !/ (completion|pointer) status=/ && !/ lint panel=/' native-input.log | tee -a native-transcript.log
awk '/^event=.* bidi$/' native-input.log | tee -a native-bidi.txt
awk '/^event=.* completion status=/' native-input.log | tee -a native-completion.txt
awk '/^event=.* pointer status=/' native-input.log | tee -a native-completion-pointer.txt
awk '/^event=.* lint panel=/' native-input.log | tee -a native-lint.txt
diff -u <(awk '1' "$1" "$2") native-transcript.log
diff -u "$3" native-bidi.txt
diff -u "$4" native-completion.txt
diff -u "$5" native-completion-pointer.txt
diff -u "$6" native-lint.txt
PRIVATE_X11
fi

replay_scene() {
    env -u WAYLAND_DISPLAY LANG=C.UTF-8 LC_ALL=C.UTF-8 \
        xvfb-run -a -s '-screen 0 1024x768x24 +extension GLX +extension XTEST' \
        bash -s -- "$@" <<'PRIVATE_SCENE'
set -euo pipefail
scene=$1
title=$2
prefix=$3
reference=$4
shape=${5:-}
log=native-$scene.log
trace=native-$scene.txt
server=()
if [[ $scene == managed ]]; then server=("$(command -v node)" "$(dirname -- "$reference")/managed-peer.mjs"); fi
timeout 20s ./target/debug/codemirror-native-gpui-probe "--$scene" "${server[@]}" > "$log" 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || :' EXIT
id=
args=()
ready=false
for attempt in {1..35}; do
    sleep .1
    id=$(xwininfo -name "$title" 2>/dev/null | awk '/Window id:/{print $4}') || :
    if [[ -z $id ]] || ! grep -Eq "^(${prefix}=initial |${prefix}-ready$)" "$log"; then continue; fi
    if [[ -n $shape ]]; then
        read -r -a args < <(awk -v name="$shape" '$1 == name {$1 = ""; print; exit}' "$log") || continue
        [[ ${#args[@]} -gt 0 ]] || continue
    fi
    ready=true
    break
done
"$ready" || { tail -30 "$log"; exit 1; }
./probe-window "$id" scene-ready || { tail -30 "$log"; exit 1; }
./probe-window "$id" "$scene" "${args[@]}" | tee "$trace" || { tail -30 "$log"; exit 1; }
wait "$app" || { tail -30 "$log"; exit 1; }
awk -v prefix="$prefix=" 'index($0, prefix) == 1' "$log" | tee -a "$trace"
diff -u "$reference" "$trace"
if [[ $scene == managed ]]; then grep '^contract=' "$log" | diff -u "$(dirname -- "$reference")/browser-managed-contract.txt" -; fi
PRIVATE_SCENE
}

replay_scene managed 'codemirror-rs managed LSP probe' managed "$probe/expected-managed.txt" shape-managed
if [[ $mode == managed-only ]]; then exit 0; fi
replay_scene goto 'codemirror-rs Go to Line probe' goto "$probe/browser-goto.txt"
replay_scene merge 'codemirror-rs merge probe' merge "$probe/browser-merge.txt"
replay_scene deletion 'codemirror-rs deletion probe' deletion "$probe/browser-deletion.txt" shape-deletion
replay_scene lsp-hover 'codemirror-rs LSP hover probe' lsp "$probe/browser-lsp-hover.txt" shape-lsp
replay_scene gutter 'codemirror-rs gutter probe' gutter "$probe/browser-gutter.txt"
replay_scene collab 'codemirror-rs collab probe' collab "$probe/browser-collab.txt"
replay_scene drag 'codemirror-rs drag probe' drag "$probe/browser-drag.txt" shape-drag

# Use the pinned parent command's original-byte ranges as the key-routing oracle.
node --input-type=module - "$repo/crates/parity-tests/tests/fixtures/markdown_lr_parent_syntax.jsonl" > browser-parent-syntax.txt <<'PARENT_ORACLE'
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const row = readFileSync(process.argv[2], 'utf8').trim().split('\n').map(JSON.parse)
    .find(row => row.name === 'HTML embedded JavaScript in a quoted fence');
assert.equal(row.steps.length, 10);
console.log(`parent=source ${JSON.stringify(row.source)}`);
for (const [i, snapshot] of [row.start, ...row.steps].entries()) {
    const [anchor, head, undirectional] = snapshot.ranges[snapshot.main];
    console.log(`parent=${i || 'initial'} anchor=${anchor} head=${head} undirectional=${undirectional} done=${snapshot.done ?? false}`);
}
PARENT_ORACLE
replay_scene parent-syntax 'codemirror-rs parent syntax probe' parent "$scratch/browser-parent-syntax.txt"

runtime=$(mktemp -d "$scratch/atspi-runtime.XXXXXX")
trap 'rm -rf -- "$runtime"' EXIT
env -u WAYLAND_DISPLAY -u AT_SPI_BUS_ADDRESS XDG_RUNTIME_DIR="$runtime" LANG=C.UTF-8 LC_ALL=C.UTF-8 \
    dbus-run-session -- xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX +extension XTEST' \
    bash -s -- "$probe" <<'PRIVATE_A11Y'
set -euo pipefail
address=$(gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.a11y.Bus.GetAddress)
IFS="'" read -r _ AT_SPI_BUS_ADDRESS _ <<< "$address"
[[ $AT_SPI_BUS_ADDRESS == "unix:path=$XDG_RUNTIME_DIR/at-spi/"* ]]
export AT_SPI_BUS_ADDRESS
gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>' >/dev/null
setxkbmap -layout us -variant intl
timeout 40s ./target/debug/codemirror-native-gpui-probe --accessibility > native-atspi.log 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || :' EXIT
id=
for attempt in {1..35}; do
    sleep .1
    id=$(xwininfo -name 'codemirror-rs native probe' 2>/dev/null | awk '/Window id:/{print $4}') || :
    if [[ -n $id ]]; then break; fi
done
[[ -n $id ]] || { tail -30 native-atspi.log; exit 1; }
node "$1/atspi.mjs" "$id" | tee native-atspi.txt || { tail -30 native-atspi.log; exit 1; }
wait "$app" || { tail -30 native-atspi.log; exit 1; }
diff -u "$1/browser-a11y.txt" native-atspi.txt
PRIVATE_A11Y
