//! Default window notifications from `@codemirror/lsp-client` 6.3.1.
//! See `docs/licenses/codemirror-lsp-client.txt`.

use serde_json::Value;

use crate::view::panels::{
    DialogConfig, DialogContent, DialogFocus, DialogRequest, PanelPlacement, show_dialog,
};

use super::{DocumentWorkspace, LspError, features::string_field, rpc::RpcMessage};

pub(super) const LOG_METHOD: &str = "window/logMessage";
pub(super) const SHOW_METHOD: &str = "window/showMessage";

/// Levels emitted by the stock `window/logMessage` handler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowLogLevel {
    Error,
    Warning,
}

/// A planned host action. The strings are untrusted data, not markup.
#[derive(Debug)]
pub enum WindowMessage {
    /// A log line with the upstream `[lsp] ` prefix. If logging to a terminal,
    /// escape control characters before writing the message.
    Log {
        level: WindowLogLevel,
        message: String,
    },
    /// A top dialog with a literal label and no focus request. Dispatch the
    /// transaction promptly to the originating attachment, not a replacement
    /// view with the same URI. The host owns rendering and dismissal.
    Show { uri: String, dialog: DialogRequest },
}

/// Plan the stock behavior for a `window/showMessage` or `window/logMessage`
/// notification the host has not handled. Show error, warning, and info in
/// the first currently attached editor in workspace order. Ignore a show
/// notification when there is no attached editor. Log only errors and warnings.
/// Other messages and message types have no action. A known notification
/// requires an integer `type` and a string `message`.
///
/// This function does not change the workspace, dispatch a transaction, write
/// a log, or register a notification handler.
pub fn server_window_message(
    workspace: &DocumentWorkspace,
    message: &RpcMessage,
) -> Result<Option<WindowMessage>, LspError> {
    let RpcMessage::Notification { method, params } = message else {
        return Ok(None);
    };
    let show = match method.as_str() {
        SHOW_METHOD => true,
        LOG_METHOD => false,
        _ => return Ok(None),
    };
    let params = params.as_ref().unwrap_or(&Value::Null);
    let kind = params
        .get("type")
        .and_then(Value::as_i64)
        .ok_or(LspError::InvalidFormat("MessageParams.type"))?;
    let text = string_field(params, "message", "MessageParams.message")?;
    if !show {
        let level = match kind {
            1 => WindowLogLevel::Error,
            2 => WindowLogLevel::Warning,
            _ => return Ok(None),
        };
        return Ok(Some(WindowMessage::Log {
            level,
            message: format!("[lsp] {text}"),
        }));
    }
    let class = match kind {
        1 => "cm-lsp-message-error",
        2 => "cm-lsp-message-warning",
        3 => "cm-lsp-message-info",
        _ => return Ok(None),
    };
    let Some((uri, state)) = workspace
        .files()
        .iter()
        .find_map(|file| file.editor_state().map(|state| (file.uri(), state)))
    else {
        return Ok(None);
    };
    Ok(Some(WindowMessage::Show {
        uri: uri.into(),
        dialog: show_dialog(
            state,
            DialogConfig {
                placement: PanelPlacement::Top,
                classes: vec!["cm-lsp-message".into(), class.into()],
                focus: DialogFocus::None,
                content: DialogContent::Prompt {
                    label: text.into(),
                    input: None,
                    submit_label: "OK".into(),
                },
            },
        ),
    }))
}
