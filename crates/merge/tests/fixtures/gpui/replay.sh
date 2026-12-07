#!/usr/bin/env bash
# Run a focused GPUI binary with the existing native-probe dependency cache.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd -P)
crates=$(cd "$here/../../../.." && pwd -P)
cache=${1:?pass the existing native GPUI probe directory}
cache=$(cd "$cache" && pwd -P)
test -d "$cache/target/debug"
scratch=$(mktemp -d); trap 'rm -rf -- "$scratch"' EXIT
mkdir "$scratch/src"; cp "$here/"*.rs "$scratch/src/"; cp "$here/../"{paired_control,frame_copy}.rs "$scratch/"
cd "$scratch"
printf '%s\n' '[package]' 'name="cm-live-merge-controls"' 'version="0.0.0"' 'edition="2024"' '[workspace]' '[dependencies]' 'serde_json="1"' \
    "codemirror-merge={path=\"$crates/merge\"}" "codemirror-state={path=\"$crates/state\"}" "codemirror-view={path=\"$crates/view\"}" \
    'gpui={package="gpui-fast",version="=0.1.13",default-features=false}' \
    'gpui-platform={package="gpui-fast-platform",version="=0.1.13",default-features=false,features=["x11"]}' > Cargo.toml
cp "$cache/Cargo.lock" Cargo.lock
export CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_TARGET_DIR="$cache/target" LIBRARY_PATH="$cache/link${LIBRARY_PATH:+:$LIBRARY_PATH}"
cargo build --offline
export binary="$CARGO_TARGET_DIR/debug/cm-live-merge-controls" here
env -u WAYLAND_DISPLAY xvfb-run -a -s '-screen 0 1024x768x24 +extension XTEST' bash <<'REPLAY'
set -euo pipefail
timeout 25s "$binary" > trace 2>err & app=$!; trap 'kill "$app" 2>/dev/null || :' EXIT
for _ in {1..100}; do if xwininfo -name 'Stock merge controls' > win 2>/dev/null && grep -q '^scene-ready' err; then break; fi; sleep .1; done
x=$(awk '/Absolute upper-left X:/{print $4}' win); y=$(awk '/Absolute upper-left Y:/{print $4}' win)
uv run --no-project python - "$x" "$y" <<'INPUT'
import ctypes as c
import sys, time
x11=c.CDLL('libX11.so.6'); xt=c.CDLL('libXtst.so.6'); x11.XOpenDisplay.restype=c.c_void_p
d=c.c_void_p(x11.XOpenDisplay(None)); x,y=map(int,sys.argv[1:]); assert d
for dx in [195,265,195,45,45,45,45,45,45,45,45]:
    time.sleep(.35); xt.XTestFakeMotionEvent(d,-1,x+dx,y+24,0); xt.XTestFakeButtonEvent(d,1,1,0); xt.XTestFakeButtonEvent(d,1,0,0); x11.XSync(d,0)
INPUT
wait "$app" || { tail -40 err; tail -20 trace; exit 1; }
awk '1' trace
diff -u <(grep -E '^(shared-widget|shared-callback|detached-edge|detached-result|ordered-control-a|ordered-control-b|paired-control-filter|paired-control-continue|frame-copy-[ab])\s' "$here/../live_merge.tsv") trace
REPLAY
