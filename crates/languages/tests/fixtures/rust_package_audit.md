# Rust language package verification

`@codemirror/lang-rust` 6.0.2 exports `rustLanguage` and `rust`. The grammar is `@lezer/rust` 1.0.3. Use `rust_language()` for the language and `rust_extension_utf16()` for the stock installed parser, metadata and worker. The Rust package does not install a completion source, linter or keymap.

| Contract | Pinned comparison |
| --- | --- |
| Grammar and recovery | The [960-case mutation matrix](rust_recovery_matrix.mjs) compares strict failure offsets and every recovering term, UTF-16 range and packed flag. A second run reads [23 Rust source files](rust_source_files.txt) and compares them directly to the pinned parser. It does not assume that their contents stay unchanged. |
| Indentation and folding | The [service matrix](rust_service_matrix.mjs) compares indentation at every position in 138 mutation cases, including simulated single and double breaks and indentation overrides. It checks folding on every line. [Configured callbacks](../../../parity-tests/tests/rust_configured_indent.rs) check precedence, delimiters, retained state and typed input. |
| Language configuration | The [handle replay](../../../parity-tests/tests/rust_language_handle.rs) compares the stock root and 300 term rows, strict offsets, parser identity, and line projection. [Attached state](../rust_unit_attachment.rs) checks highlights, brackets, folds, bidi properties and language data across edits and reconfiguration. |
| Fragments and scheduling | The [viewport replay](../rust_stock_viewport.rs) compares physical tree and buffer identity, covered length and tree end independently. The [private work](wast_xml_timed_private.mjs) and [clock](lezer_idle_clock.mjs) oracles support `--rust`. A filtered publication does not overwrite a retained state. |
| Mounted behavior | The [quoted fence](rust_fence_host.mjs) crosses two source ranges. The [X11 replay](../../../parity-tests/host-probes/x11/wast-xml/replay.sh) uses actual GPUI layout and timers: a stale ticket is rejected, private work becomes public, and the direct strict worker fails at the pinned offset 8,388. The [factory-switch browser](lr_factory_switch_browser.mjs) uses real Chromium idle callbacks and scrolling; the [standalone consumer](../../../codemirror/tests/lr_factory_switch.rs) checks the Rust and JSON tree digests and retention through parser replacement. |

The lossless package interface uses UTF-16. A checked byte offset cannot split a scalar. A round-quota adapter, synchronous byte fallback, or caller-defined function that exceeds native resource limits is not a timing comparison against JavaScript. The replay does not compare syntax analysis to the Rust compiler or compare font rasterization.

Run the following from the repository root with the local archives installed. The [archive preparation command](cpp_integration_audit.md#header-replay) downloads the public pins for the real-source comparison. On Windows, put system `tar.exe` before Git's `tar`.

```sh
l=crates/languages/tests/fixtures
p=crates/parity-tests/tests/fixtures
a=${PINNED_ARCHIVES:-target/cm-reference/archives}
node "$l/rust_recovery_matrix.mjs" "$a" | diff --strip-trailing-cr - "$l/rust_recovery_matrix.jsonl"
node "$l/rust_service_matrix.mjs" "$a" | diff --strip-trailing-cr - "$l/rust_service_matrix.tsv"
# Only the ignored real-source comparison needs Node and the archives.
PINNED_ARCHIVES="$a" cargo test --locked -p codemirror-languages --test rust_recovery_matrix -- --include-ignored
cargo test --locked -p codemirror-languages --test 'rust_*' --test markdown_unit_rust --test lr_timed_host_clock
cargo test --locked -p codemirror-parity-tests --test 'rust_*'
node "$p/capture_browser_fixture.mjs" "$a" "$CHROME" @codemirror/lang-rust,@codemirror/lang-json "$l/lr_factory_switch_browser.mjs" "$p/capture_static_browser_driver.mjs"
```
