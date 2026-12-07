# Managed LSP client: `@codemirror/lsp-client` 6.3.1

`managed_stock.json` records all 27 **runtime** exports from the verified ESM package. Chromium ran the two stock compositions in mounted editors and used the public completion command to query the picker. It recorded the key groups, their order around a control binding, the diagnostics capability, the number of published diagnostics, the positional sources, provider call counts, and displayed completion labels. The native replay is `../utf16_session/stock.rs`. This is an API and routing audit, not a claim that Rust implements the JavaScript object model or browser rendering.

## Runtime exports

| Pinned export | Native path and contract | Executable evidence |
| --- | --- | --- |
| `LSPClient` | `Utf16Session` and its `Utf16LspClient` coordinate synchronization, initialization, admission, cancellation, timeout and reply IDs. The host supplies transport, timer wakes and reconnect policy. | [session], [peer] |
| `LSPPlugin` | `plugin` binds the view and tracks accepted edits. Removing the default binding closes its file. Removing a `document_plugin` binding detaches only the view; `close_document` ends the file lifetime. The host supplies the language ID. Documentation has a native block tree and a linear text fallback. The [public plugin replay](public_plugin.md) covers the optional local HTML-data callback and explicit-snapshot position conversions. | [lifetime], [files] |
| `Workspace` | `Utf16DocumentWorkspace` tracks one synchronized file per URI. The host can retain it without a view, bind a replacement, and complete independent `FileRequest` and `DisplayRequest` receipts. `workspace_updates` controls mutation separately. | [composition], [files], [deferred] |
| `WorkspaceMapping` | `Utf16DocumentWorkspace::mapping()` captures synchronized UTF-16 documents. `Utf16WorkspaceMapping::changes` and `map_position` map accepted changes across syncs and view replacements. Drop the handle to release it. A close/reopen invalidates the mapping. | [files], [deferred] |
| `closeReferencePanel` | `run_stock(CloseReferencePanel)` dispatches the close effect in the authorized view. It declines if the panel is absent. | [composition], [references] |
| `findReferences` | `run_stock(FindReferences)` requests references at the primary head. One preview receipt per location joins in server order. Denials contribute no rows. A cross-file row activation gets a separate display receipt. | [references], [deferred], [mounted] |
| `findReferencesKeymap` | `stock::find_references_keymap`: Shift-F12 requests references with `preventDefault`; Escape closes the panel without forced suppression. | [composition] |
| `formatDocument` | `run_stock(FormatDocument)` sends the current indentation options even if the server did not advertise formatting. Delivery requires the original attachment and update permission. | [session], [formatting] |
| `formatKeymap` | `stock::format_keymap`: Shift-Alt-f, with `preventDefault`. | [composition] |
| `hoverTooltips` | `hover_tooltips_utf16` registers dwell and edit dismissal. `StockEditor::hover_request` takes the installed source's dwell call. The host owns pointer geometry, hover-call completion, and safe rendering of a `SessionOverlay`. | [composition], [mounted] |
| `jumpToDeclaration` | `run_stock(JumpToDeclaration)` checks `declarationProvider` and requests `textDocument/declaration`. No default key. | [composition], [navigation] |
| `jumpToDefinition` | `run_stock(JumpToDefinition)` checks `definitionProvider` and uses only the first location. Like the other three jumps it waits for a host display decision for a cross-file target; a same-file jump uses the source directly. | [navigation], [deferred], [mounted] |
| `jumpToDefinitionKeymap` | `stock::jump_to_definition_keymap`: F12, with `preventDefault`. | [composition] |
| `jumpToImplementation` | `run_stock(JumpToImplementation)` checks `implementationProvider` and requests `textDocument/implementation`. No default key. | [composition], [navigation] |
| `jumpToTypeDefinition` | `run_stock(JumpToTypeDefinition)` checks `typeDefinitionProvider` and requests `textDocument/typeDefinition`. No default key. | [composition], [navigation] |
| `languageServerExtensions` | `language_server_extensions()` selects push diagnostics and the 500 ms sync timer. `Utf16Session::attach_stock` mounts the client binding, native picker with positional LSP source, hover source, editor key group and signature extension. For an existing binding, install `StockEditor::new(id).extension()` and retain the handle. | [composition], [events] |
| `languageServerSupport` | Select `LanguageServerExtensions::legacy()` in `Utf16Session::with_extensions`, then call `attach_stock`. This installs the same editor features without the diagnostics notification handler, capability or timer. | [composition] |
| `nextSignature` | `run_stock(Signature(Next))` selects the next overload in the authorized overlay. At the last overload it consumes the command without a new request. | [composition], [signature] |
| `prevSignature` | `run_stock(Signature(Previous))` selects the previous overload. At the first overload it consumes the command without a new request. | [composition], [signature] |
| `renameKeymap` | `stock::rename_keymap`: F2, with `preventDefault`. | [composition] |
| `renameSymbol` | `run_stock(RenameSymbol)` opens a literal, focused word prompt or asks the host to refresh and select its input. `finish_rename` checks the dialog ID and attachment. Cancellation sends nothing. Submission queues a request for the current word. Workspace edits require authorization for the full batch. | [composition], [files] |
| `serverCompletion` | `SessionCompletionSource::server_completion(false)` installs the picker and registers positional language data. With `true`, the picker queries only the LSP source. Other positional data remains available. Compose with `completion_valid_for_utf16` for a custom validity predicate. | [composition], [mounted] |
| `serverCompletionSource` | `SessionCompletionSource::extension` registers only the deferred provider. `drive` routes its receipt and matching RPC result through the native autocomplete session. An overlay token does not itself authorize document edits. | [events], [peer] |
| `serverDiagnostics` | `Utf16NotificationExtension::Diagnostics` handles accepted publications at its position in the ordered handler list. The current session bundle includes this handler and the sync timer. `receive` applies a checked batch through the authorized view's lint extension. | [composition], [diagnostics] |
| `showSignatureHelp` | `run_stock(Signature(Show))` installs signature support if absent, then requests help for the current head and active context. The peer cannot supply the overlay token. | [composition], [mounted] |
| `signatureHelp` | `stock::signature_help(true)` registers signature support and its high-priority keys. With `false` it installs no keys. `activate_signature` binds accepted editor updates to a host-authorized token after initialization. | [events], [signature] |
| `signatureKeymap` | `stock::signature_keymap`: Mod-Shift-Space shows help; Mod-Shift-ArrowUp and Mod-Shift-ArrowDown select overloads. None sets `preventDefault`. | [composition] |

[composition]: ../utf16_session/stock.rs
[session]: ../utf16_session.rs
[events]: ../utf16_session/events.rs
[peer]: ../utf16_session/ty.rs
[lifetime]: ../utf16_client_lifecycle.rs
[files]: ../utf16_session/workspace.rs
[deferred]: ../utf16_session/deferred_workspace.rs
[mounted]: ../../../parity-tests/host-probes/x11/managed-contract.sh
[references]: ../utf16_references.rs
[formatting]: ../pinned_formatting.rs
[navigation]: ../utf16_navigation_open_target.rs
[signature]: ../utf16_signature.rs
[diagnostics]: ../utf16_notification_routing.rs

`Transport`, `WorkspaceFile`, `LSPClientConfig`, and `LSPClientExtension` are type exports, not additional runtime exports.

## Host contract

1. Select the bundle before attaching views. Initialize with the capabilities for that bundle and the features the host can present. Retain the `StockEditor` per attachment.
2. Run `StockEditor::drive` after initialization, accepted updates, due timers and peer replies. This activates the signature watcher and drives the completion receipt. Use the session deadline, the picker's next wake and the view hover deadline. Run `poll` while the writer is writable. A host that drives these features separately can use their individual handles.
3. Dispatch the installed `LanguageServerCommand` key groups with a per-view `KeyDispatcher`, or call `run_stock` from a menu. Completion and signature keys retain their own precedence. Hosts with several command types must preserve group order when they combine dispatchers.
4. Supply the original transport epoch and complete size-limited body to `receive`. For custom notifications, start with `session.notification_config()`; insert client and extension handlers and use `receive_with_handlers` on each body. A claimed method does not reach later handlers. Unknown or stale diagnostics fall through. Known window methods consume even when no action is necessary. The returned notification is an observation after routing, not another action to apply.
5. `view` looks up an existing displayed editor. `authorize_updates` must approve the requested target set. Window messages never open a URI: the first displayed attachment in workspace order receives the literal dialog if authorized. Warning and error log messages go to `log_message` as UTF-16 units. The host must escape controls before terminal output. Revoke overlay tokens and dismiss visible UI when focus, source or transport lifetime changes.

6. For a custom workspace, drain `workspace_requests` on the host event loop. Keep each receipt with its local operation. Never dispatch receipts by URI or by a number supplied by the peer. See [the lifecycle contract](managed_contract.md) for the join, revalidation and cancellation rules.

## Remaining scope

All 27 pinned runtime names have a native route and evidence above. This is coverage of the public **stock editor behavior and workspace lifecycle**, not a JavaScript ABI or permission to perform arbitrary LSP operations.

- The default workspace has one editor per file. Optional custom multi-view synchronization is host policy, not a missing stock writer. The native managed path requires one authoritative attachment at a time. The pin permits a host to return an arbitrary editor for a cold jump; the managed route requires a host-authorized bound destination. The lower-level display planner also accepts an unattached state for a cold key.
- A matched RPC result can wait on independent host completions. No event loop, Promise microtask order or subclass object identity is reproduced. Rust uses owned mappings, request IDs and receipts. Custom object/array requests can also use `request_with_params` and `cancel_request` on `LspSession` or `StdioTransport` to cancel by shared parameter identity. A callback cannot confer preview, display and edit rights interchangeably.
- Rich documentation has native block layout. The [GPUI renderer](../../native/README.md) paints shared table columns, nested list controls, shaped link ranges and a projected host replacement. The mounted replay checks actual pointer hits, code fill, keyword ink and class-scoped replacement ink. An explicitly supplied `HtmlRenderer` can receive and return HTML data, but no native editor mounts it. The stock HTML-data method uses a Rust serializer tested against exact Marked output. The native renderer supports title dwell, link focus and horizontal column spans, but does not implement general CSS or link navigation. See the [public rendering evidence](public_plugin.md). The host owns paint, focus, language lookup, input, file loading and transport. Checked command failures and `poll_with_host` timeouts use native error dialogs, not DOM nodes.
- Text payloads keep UTF-16 units. URIs and protocol error envelopes require scalar strings. Unsupported resource operations, `LocationLink`, stale bindings and unsafe workspace edits are not silently accepted. General protocol extensions use the transport and lower-level RPC APIs; stock commands do not execute peer-supplied actions.

## Packaged contract

The [packaged consumer](../../../parity-tests/host-probes/x11/lsp-package/replay.sh) checks the whole matrix from one extracted archive. Neither its renderer nor its session tests can resolve a workspace component crate. The 27-name assertion checks inventory; it is **not** the behavior test. The command trace compares actual wire method order, four resulting heads, an unsynchronized workspace mapping, rename submission, two panel-close results and five signature labels. GPUI runs the stock bindings from real XTest keys. Three jumps without stock keys use local menu bindings. The legacy and current mounted editors separately receive the same diagnostic. Chrome uses the pinned public functions on a mounted editor. Other package tests check the individual key groups, both provider composition modes, workspace lifetimes and the installed dwell source. The framed GPUI scene separately checks display callbacks, hover, signature, picker, link hits and accepted edits.

## Reproduction

From the repository root, use the pinned local npm archive directory and a trusted Chromium executable:

```sh
node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs \
  "$ARCHIVES" "$CHROMIUM" @codemirror/lsp-client \
  crates/lsp-client/tests/fixtures/managed_stock.mjs > /tmp/managed_stock.json
cmp /tmp/managed_stock.json crates/lsp-client/tests/fixtures/managed_stock.json
cargo test --offline --locked -p codemirror-lsp-client --test utf16_session
```

[The mounted comparison][mounted] also verifies deferred previews and displays against the pin on a private X11 display using a local framed peer. Its Mod-Shift-Space event goes through the installed key group to the managed command. The scene checks display, dismissal, revoked-token delivery, and document synchronization. It is not a general-purpose file opener or language server launcher.
