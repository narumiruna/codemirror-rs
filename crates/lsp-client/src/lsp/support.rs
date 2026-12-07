//! Headless feature bundles from `@codemirror/lsp-client` 6.3.1.
//! See `docs/licenses/codemirror-lsp-client.txt`.

use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::{
    Text,
    view::{keymap::KeyBinding, tooltips::HoverTooltip},
};

use super::{
    DiagnosticPublication, DocumentWorkspace, LspError,
    diagnostics::SYNC_DELAY,
    features::hover_tooltips,
    rpc::RpcMessage,
    server_diagnostics,
    signature::{SIGNATURE_KEYMAP, SignatureCommand},
};

/// Build parameters for [`super::rpc::LspSession::initialize`] or a native
/// transport. Supply capabilities for the features that the host supports.
/// Use [`LanguageServerExtensions::client_capabilities`] for the native bundle.
/// Extension capabilities apply in the supplied order, without JavaScript
/// object inheritance. A null extension value does not replace an existing
/// field. When both values are objects or arrays, merge their properties;
/// arrays participating in that merge supply numeric property names.
///
/// `None` omits `initializationOptions`; `Some(Value::Null)` sends it
/// explicitly. An absent or empty root URI is sent as `null`, as in the pin.
pub fn initialize_params(
    base_capabilities: Value,
    root_uri: Option<&str>,
    initialization_options: Option<Value>,
    extension_capabilities: impl IntoIterator<Item = Value>,
) -> Map<String, Value> {
    let capabilities = extension_capabilities
        .into_iter()
        .fold(base_capabilities, merge_capabilities);
    let mut params = Map::from_iter([
        ("processId".into(), Value::Null),
        (
            "clientInfo".into(),
            json!({"name": "@codemirror/lsp-client"}),
        ),
        (
            "rootUri".into(),
            json!(root_uri.filter(|uri| !uri.is_empty())),
        ),
        ("capabilities".into(), capabilities),
    ]);
    if let Some(options) = initialization_options {
        params.insert("initializationOptions".into(), options);
    }
    params
}

fn merge_capabilities(base: Value, add: Value) -> Value {
    if add.is_null() {
        return base;
    }
    if !(base.is_object() || base.is_array()) || !(add.is_object() || add.is_array()) {
        return add;
    }
    fn properties(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(fields) => fields,
            Value::Array(items) => items
                .into_iter()
                .enumerate()
                .map(|(index, item)| (index.to_string(), item))
                .collect(),
            _ => unreachable!("capability properties require an object or array"),
        }
    }
    let mut merged = properties(base);
    for (name, value) in properties(add) {
        let value = match merged.remove(&name) {
            Some(base) => merge_capabilities(base, value),
            None => value,
        };
        merged.insert(name, value);
    }
    Value::Object(merged)
}

/// Commands supplied by the default bundle. The host runs them using the
/// native request adapters and its own interface. The [`super::references`]
/// module also supplies transactions for the headless reference panel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LanguageServerCommand {
    FormatDocument,
    /// Plan the prompt with [`super::rename_symbol`].
    RenameSymbol,
    JumpToDefinition,
    JumpToDeclaration,
    JumpToTypeDefinition,
    JumpToImplementation,
    FindReferences,
    CloseReferencePanel,
    Signature(SignatureCommand),
}

type Binding = KeyBinding<LanguageServerCommand>;

fn prevent(key: &str, command: LanguageServerCommand) -> Binding {
    KeyBinding {
        prevent_default: true,
        ..KeyBinding::new(key, command)
    }
}

pub fn format_keymap() -> [Binding; 1] {
    [prevent(
        "Shift-Alt-f",
        LanguageServerCommand::FormatDocument,
    )]
}
pub fn rename_keymap() -> [Binding; 1] {
    [prevent("F2", LanguageServerCommand::RenameSymbol)]
}
pub fn jump_to_definition_keymap() -> [Binding; 1] {
    [prevent("F12", LanguageServerCommand::JumpToDefinition)]
}
pub fn find_references_keymap() -> [Binding; 2] {
    [
        prevent("Shift-F12", LanguageServerCommand::FindReferences),
        KeyBinding::new("Escape", LanguageServerCommand::CloseReferencePanel),
    ]
}
pub fn signature_keymap() -> [Binding; 3] {
    SIGNATURE_KEYMAP.map(|(key, cmd)| KeyBinding::new(key, LanguageServerCommand::Signature(cmd)))
}
pub(super) fn editor_keymap() -> impl Iterator<Item = Binding> {
    format_keymap()
        .into_iter()
        .chain(rename_keymap())
        .chain(jump_to_definition_keymap())
        .chain(find_references_keymap())
}

/// The default LSP feature configuration. Completion, hover, formatting,
/// rename, navigation, references, and signature help use the native request
/// adapters. This bundle supplies their capabilities, default bindings, and
/// a hover source. The host installs the source, runs timers, and owns I/O.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LanguageServerExtensions {
    diagnostics: bool,
}

/// The current upstream bundle, including push diagnostics.
pub const fn language_server_extensions() -> LanguageServerExtensions {
    LanguageServerExtensions { diagnostics: true }
}

/// Open a document and return the bundle and the `didOpen` message. Like
/// upstream's deprecated `languageServerSupport`, this does not add push
/// diagnostics. To use the current bundle, configure it separately and call
/// [`DocumentWorkspace::open_file`] directly.
pub fn language_server_support(
    workspace: &mut DocumentWorkspace,
    uri: impl Into<String>,
    language_id: impl Into<String>,
    doc: Text,
) -> Result<(LanguageServerExtensions, Value), LspError> {
    let did_open = workspace.open_file(uri, language_id, doc)?;
    Ok((LanguageServerExtensions { diagnostics: false }, did_open))
}

impl LanguageServerExtensions {
    /// The deprecated languageServerSupport composition omits push diagnostics.
    pub const fn legacy() -> Self {
        Self { diagnostics: false }
    }

    /// Native capabilities for the `capabilities` field in `initialize`.
    /// The native picker accepts LSP snippets. A host must supply its own
    /// Markdown renderer and window message UI to advertise those capabilities.
    pub fn client_capabilities(self) -> Value {
        let mut text_document = json!({
            "completion": {
                "completionItem": {
                    "snippetSupport": true,
                    "documentationFormat": ["markdown", "plaintext"],
                    "insertReplaceSupport": false,
                },
                "completionList": {
                    "itemDefaults": ["commitCharacters", "editRange", "insertTextFormat"],
                },
                "completionItemKind": {"valueSet": []},
                "contextSupport": true,
            },
            "hover": {"contentFormat": ["markdown", "plaintext"]},
            "formatting": {},
            "rename": {},
            "signatureHelp": {
                "contextSupport": true,
                "signatureInformation": {
                    "documentationFormat": ["markdown", "plaintext"],
                    "parameterInformation": {"labelOffsetSupport": true},
                    "activeParameterSupport": true,
                },
            },
            "definition": {},
            "declaration": {},
            "implementation": {},
            "typeDefinition": {},
            "references": {},
        });
        if self.diagnostics {
            text_document["publishDiagnostics"] = json!({"versionSupport": true});
        }
        json!({"textDocument": text_document})
    }

    /// Default editor bindings, with the high-priority signature keys first.
    /// Declaration, type definition, and implementation have no default keys.
    pub fn keymap(self) -> Vec<KeyBinding<LanguageServerCommand>> {
        signature_keymap()
            .into_iter()
            .chain(editor_keymap())
            .collect()
    }

    /// Create the stock hover source with the default dwell time. Retain the
    /// registration and install its extension in the editor state.
    pub fn hover_tooltips(self) -> HoverTooltip {
        hover_tooltips(Duration::ZERO)
    }

    /// The debounce delay for a bundle that supports push diagnostics.
    /// To get one-shot timer plans for an attached view, use
    /// [`super::LspClient::attach_with_diagnostics_sync`].
    pub fn diagnostics_sync_delay(self) -> Option<Duration> {
        self.diagnostics.then_some(SYNC_DELAY)
    }

    /// Dispatch a server message to the diagnostics adapter if enabled. Pass
    /// other server messages to the applicable host handler.
    pub fn receive_notification(
        self,
        workspace: &DocumentWorkspace,
        message: &RpcMessage,
    ) -> Result<Option<DiagnosticPublication>, LspError> {
        if self.diagnostics {
            server_diagnostics(workspace, message)
        } else {
            Ok(None)
        }
    }
}
