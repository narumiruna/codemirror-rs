# X11 setup replay

`browser.txt` is a capture from Chrome for Testing 159.0.8154.6 on Linux. The capture uses `codemirror` 6.0.2 and the package integrity pins in `docs/codemirror-upstream.json`. To verify it from the repository root:

```sh
scene=crates/parity-tests/host-probes/x11/setup
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs \
  "$archives" "$chrome" codemirror "$scene/browser.mjs" "$scene/driver.mjs" > /tmp/setup-browser.txt
diff -u "$scene/browser.txt" /tmp/setup-browser.txt
```

The parent `x11/replay.sh` builds and runs the independent `setup` binary. To repeat only this scene after a build, run `bash /absolute/path/to/setup/replay.sh` from the build scratch directory. Input goes to a private Xvfb server. `native-setup.txt` contains the compared output.

Each JSON row records the checkpoint, editor focus, document, UTF-16 anchor and head, line numbers, completion rows (`*` marks the selection), source calls, document-changing transactions, and key consumption. The following line records four RGB samples: editor line, number lane, and both option rows. When a surface is absent, the sample reads the exposed background. Chromium samples the compositor screenshot. The X client waits for a new GPUI frame marker and reads window pixels. Neither renderer reads the other renderer's geometry or color output.

This scene uses one unwrapped line, a supplementary-character prefix, a US keyboard, and one optional synchronous language-data source. It does not compare font rasterization, arbitrary popup geometry, asynchronous provider replies, IME, or production editor integration.
