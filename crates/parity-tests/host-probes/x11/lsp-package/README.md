# Packaged LSP contract

Run `bash crates/parity-tests/host-probes/x11/lsp-package/replay.sh "$ARCHIVES" "$CHROME"` as an unprivileged Linux user. Use the verified Chrome binary and archive directory in [the managed replay](../../../../lsp-client/tests/fixtures/managed_contract.md). Set `RUFF` and `TY` to the trusted Ruff 0.14.10 and ty 0.0.109 executables. Put the trusted Node executable on `PATH`. Use a Linux `CARGO_TARGET_DIR` to reuse compiled registry dependencies. The Rust and X11 dependencies must be available offline.

The script packages the source with `scripts/package_crate.py`, extracts the `.crate` into a new directory and builds an external consumer. Cargo metadata must resolve exactly three local packages: the consumer, its renderer, and the extracted `codemirror-rs`. In particular, the renderer's relative dependency resolves to that same archive, not to the original checkout. The integration tests use the public package imports and the fixtures shipped in the archive. Packaging does not publish anything.

## Observed results

The verification used a WSL source-only snapshot (no `.git`, workspace target tree or worktree). The script prints the digest of each `codemirror-rs-0.4.0.crate` it tests. This is not a release.

| Gate | Result |
| --- | --- |
| Stock HTML | The extracted LSP implementation contains only Rust sources and the dependency graph excludes the JavaScript engine. The public test binary compares the original 24 stock rows and the [844-input differential matrix](../../../../lsp-client/tests/fixtures/marked_matrix.md), including every code language and body. Mounted Chromium checks every matrix input with `LSPPlugin.docToHTML`, language lookup and a final sanitizer. Two highlighted captures check the replacement HTML. The stock tests also run with an empty `PATH` and a process limit of one. |
| Package inventory and composition | Mounted Chrome `159.0.8154.6` replayed `@codemirror/lsp-client` `6.3.1` from SHA-512-verified npm archives. The [matrix](../../../../lsp-client/tests/fixtures/managed_stock.md) covers all 27 runtime exports. Both keymap compositions, diagnostics, provider override modes, original workspace view and missing file/display behavior matched. |
| Consumer tests | 17 public-plugin and 36 managed-session tests passed, none ignored. These include framed cancellation, local Ruff formatting and ty completion/signature requests. |
| GPUI command window | Legacy/current diagnostics: `0/1`, capability `false/true`. The stock bindings and three local menu keys issued definition, declaration, implementation, typeDefinition, formatting, rename, references and signatureHelp, in that order. Heads: `1,2,3,4`. Mapped column: `2`. Close results: `true,false`. Signatures: `a,b,b,a,a`. The script compares the values with Chrome's `managed_stock.json`, not a list of symbol names. |
| GPUI managed window | The framed peer, XTest input, code and class paint, and all 13 shared browser observations passed the existing `managed-contract.sh` comparisons using the packaged binary. |
| GPUI documentation window | Rightmost underline columns: `231` and `232` in the two-column and merged rows. The driver required a painted title with ink on dwell and its removal on exit. Tab painted focus. Tab, Enter and Shift-Tab produced exactly the browser transcript `#right`, `#two`, `#one`. A click in the gap produced no callback. |
| Component checks | 193 LSP tests passed on Linux with ignored peer tests enabled. Scoped formatting and Clippy passed, including the native renderer Clippy check. Workspace formatting reported differences outside LSP. Windows MSVC passed all 16 applicable `public_plugin` tests. |

The GPUI replay compares observable behavior, not all browser pixels. For example, the native renderer supports `colspan`, not `rowspan`. No untrusted HTML is mounted and no destination is opened. See the [public plugin audit](../../../../lsp-client/tests/fixtures/public_plugin.md) for the parser limits, native projection and position API boundaries.
