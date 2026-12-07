#!/usr/bin/env bash
# Run from the GPUI scratch directory; build only this additional scene.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
if ! cmp -s "$here/scroll.rs" src/bin/lint-panel.rs; then
    install -Dm644 "$here/scroll.rs" src/bin/lint-panel.rs
fi
env LIBRARY_PATH="$PWD/link${LIBRARY_PATH:+:$LIBRARY_PATH}" CARGO_TARGET_DIR="$PWD/target" \
    cargo build --offline --locked --bin lint-panel
cc -Wall -Wextra -Werror "$here/input.c" -o lint-review-input -lX11 -l:libXtst.so.6
runtime=$(mktemp -d "$PWD/lint-atspi.XXXXXX")
trap 'rm -rf -- "$runtime"' EXIT
env -u WAYLAND_DISPLAY -u AT_SPI_BUS_ADDRESS XDG_RUNTIME_DIR="$runtime" LANG=C.UTF-8 LC_ALL=C.UTF-8 \
    dbus-run-session -- xvfb-run -a -s '-noreset -screen 0 1024x768x24 +extension GLX +extension XTEST' \
    bash -s -- "$here" <<'PRIVATE_LINT'
set -euo pipefail
address=$(gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.a11y.Bus.GetAddress)
IFS="'" read -r _ AT_SPI_BUS_ADDRESS _ <<< "$address"
[[ $AT_SPI_BUS_ADDRESS == "unix:path=$XDG_RUNTIME_DIR/at-spi/"* ]]
export AT_SPI_BUS_ADDRESS
gdbus call --session -d org.a11y.Bus -o /org/a11y/bus -m org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>' >/dev/null
timeout 90s ./target/debug/lint-panel >lint-panel.log 2>&1 &
app=$!
trap 'kill "$app" 2>/dev/null || :' EXIT
for i in {1..80}; do
    id=$(xwininfo -name 'codemirror-rs lint scrolling' 2>/dev/null | awk '/Window id:/{print $4}') || :
    [[ -n $id ]] && break
    sleep .1
done
[[ -n $id ]] && node "$1/scroll-atspi.mjs" "$id" && wait "$app" || { tail -30 lint-panel.log; exit 1; }
PRIVATE_LINT
