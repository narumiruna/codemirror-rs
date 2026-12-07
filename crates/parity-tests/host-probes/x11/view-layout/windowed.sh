#!/usr/bin/env bash
# Called by replay.sh from its output directory after the shared build.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd -P)
runtime=$(mktemp -d)
trap 'rm -rf -- "$runtime"' EXIT
env -u WAYLAND_DISPLAY -u AT_SPI_BUS_ADDRESS XDG_RUNTIME_DIR="$runtime" LANG=C.UTF-8 LC_ALL=C.UTF-8 \
    dbus-run-session -- xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX +extension XTEST' bash -s -- "$1" "$here" <<'PRIVATE_VIEW'
set -euo pipefail
address=$(gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.a11y.Bus.GetAddress)
IFS="'" read -r _ AT_SPI_BUS_ADDRESS _ <<< "$address"
[[ $AT_SPI_BUS_ADDRESS == "unix:path=$XDG_RUNTIME_DIR/at-spi/"* ]]
export AT_SPI_BUS_ADDRESS
gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>' >/dev/null
timeout 45s "$1" --windowed >windowed.log 2>&1 & app=$!
trap 'kill "$app" 2>/dev/null || :' EXIT
id=
for _ in {1..80}; do
    id=$(xwininfo -name 'codemirror-rs virtual view' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -n $id ]] && break
    sleep .1
done
[[ -n $id ]] && node "$2/windowed-atspi.mjs" "$id" >windowed-native.txt && wait "$app" || { tail -40 windowed.log; exit 1; }
diff -u <(tr -d '\r' <"$2/windowed.txt") windowed-native.txt
PRIVATE_VIEW
