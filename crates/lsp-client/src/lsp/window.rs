//! Default window notifications from `@codemirror/lsp-client` 6.3.1.
//! See `docs/licenses/codemirror-lsp-client.txt`.

use serde_json::{Value, value::RawValue};

use codemirror_state::utf16::EditorState as UnitEditorState;

use crate::view::{
    panels::{
        DialogConfig, DialogContent, DialogFocus, DialogRequest, PanelPlacement, show_dialog,
    },
    utf16::panels::{
        DialogConfig as UnitDialogConfig, DialogFocus as UnitDialogFocus,
        DialogRequest as UnitDialogRequest, show_dialog as show_unit_dialog,
    },
};

use super::{
    DocumentWorkspace, LspError, Utf16DocumentId, Utf16DocumentWorkspace,
    features::string_field,
    rpc::RpcMessage,
    wire::{object, required, units},
};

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
        let Some(level) = log_level(kind) else {
            return Ok(None);
        };
        return Ok(Some(WindowMessage::Log {
            level,
            message: format!("[lsp] {text}"),
        }));
    }
    let Some(class) = message_class(kind) else {
        return Ok(None);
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

fn log_level(kind: i64) -> Option<WindowLogLevel> {
    match kind {
        1 => Some(WindowLogLevel::Error),
        2 => Some(WindowLogLevel::Warning),
        _ => None,
    }
}

fn message_class(kind: i64) -> Option<&'static str> {
    match kind {
        1 => Some("cm-lsp-message-error"),
        2 => Some("cm-lsp-message-warning"),
        3 => Some("cm-lsp-message-info"),
        _ => None,
    }
}

/// A window notification plan that preserves every UTF-16 code unit.
/// It does not display or log anything.
#[derive(Debug)]
pub enum Utf16WindowMessage {
    /// The message starts with `[lsp] `. Escape control characters before
    /// writing it to a terminal.
    Log {
        level: WindowLogLevel,
        message: Vec<u16>,
    },
    /// A top dialog with a literal label, no input, an `OK` button, and no
    /// focus request. Check that `target` still names the displayed editor's
    /// open lifetime before showing it. The host renders and dismisses it.
    Show {
        target: Utf16DocumentId,
        placement: PanelPlacement,
        focus: UnitDialogFocus,
        classes: [&'static str; 2],
        label: Vec<u16>,
        submit_label: &'static str,
    },
}

impl Utf16WindowMessage {
    /// Prepare, but do not dispatch, the dialog for the supplied displayed
    /// editor. Require the same open lifetime and current workspace draft.
    /// A log action does not prepare a dialog.
    pub fn dialog(
        &self,
        workspace: &Utf16DocumentWorkspace,
        editor: &Utf16DocumentId,
        state: &UnitEditorState,
    ) -> Option<UnitDialogRequest> {
        let Self::Show {
            target,
            placement,
            focus,
            classes,
            label,
            submit_label,
        } = self
        else {
            return None;
        };
        let target = workspace.file(target)?;
        if !std::ptr::eq(workspace.file(editor)?, target) || target.draft() != state.text() {
            return None;
        }
        Some(show_unit_dialog(
            state,
            UnitDialogConfig {
                placement: *placement,
                focus: *focus,
                classes: classes
                    .iter()
                    .map(|name| name.encode_utf16().collect())
                    .collect(),
                label: label.clone(),
                input: None,
                submit_label: submit_label.encode_utf16().collect(),
            },
        ))
    }
}

/// Plan the stock action from a validated notification's original `params`
/// JSON. Call this only for a notification the host has not handled. Supply
/// the displayed editor IDs in workspace order. Use the first ID still open
/// in this workspace, or ignore a show notification when none is open.
///
/// Error, warning, and info levels can show a dialog. Only errors and
/// warnings can log. A known method requires an integer `type` and a string
/// `message`. The result contains data, not trusted markup.
pub fn server_window_message_utf16(
    workspace: &Utf16DocumentWorkspace,
    displayed: &[Utf16DocumentId],
    method: &str,
    params_json: &str,
) -> Result<Option<Utf16WindowMessage>, LspError> {
    let show = match method {
        SHOW_METHOD => true,
        LOG_METHOD => false,
        _ => return Ok(None),
    };
    const KIND: &str = "MessageParams.type";
    const MESSAGE: &str = "MessageParams.message";
    let raw: &RawValue =
        serde_json::from_str(params_json).map_err(|_| LspError::InvalidFormat(KIND))?;
    let fields = object(raw, KIND)?;
    let kind: i64 = serde_json::from_str(required(&fields, "type", KIND)?.get())
        .map_err(|_| LspError::InvalidFormat(KIND))?;
    let text = units(required(&fields, "message", MESSAGE)?, MESSAGE)?;
    if !show {
        return Ok(log_level(kind).map(|level| Utf16WindowMessage::Log {
            level,
            message: "[lsp] ".encode_utf16().chain(text).collect(),
        }));
    }
    let Some(class) = message_class(kind) else {
        return Ok(None);
    };
    Ok(displayed
        .iter()
        .find(|id| workspace.file(id).is_some())
        .map(|target| Utf16WindowMessage::Show {
            target: target.clone(),
            placement: PanelPlacement::Top,
            focus: UnitDialogFocus::None,
            classes: ["cm-lsp-message", class],
            label: text,
            submit_label: "OK",
        }))
}
