//! Push diagnostics from `@codemirror/lsp-client` 6.3.1.
//! See `docs/licenses/codemirror-lsp-client.txt`.

use std::sync::Arc;

use serde_json::{Value, value::RawValue};

use crate::{
    Assoc, MapMode,
    lint::{Diagnostic, Severity, utf16::batch},
};

use super::{
    DocumentWorkspace, LspError, Range, Utf16DocumentWorkspace, Utf16WorkspaceFile,
    features::{PositionLines, byte_range},
    position::unit_range,
    rpc::RpcMessage,
    wire::{object, optional, range, required, units},
};

mod sync;

pub use sync::DiagnosticsSyncTimer;
pub(super) use sync::{DiagnosticsSync, SYNC_DELAY};

pub(super) const PUBLISH_METHOD: &str = "textDocument/publishDiagnostics";

/// Replace the diagnostics for one open document. Apply to the same draft
/// used to handle the notification, with [`crate::lint::set_diagnostics_for`].
/// An empty list clears the diagnostics. Messages are plain text.
#[derive(Debug)]
pub struct DiagnosticPublication {
    pub uri: String,
    /// The synchronized version used to interpret positions, even if omitted
    /// in the notification. It does not include changes pending in the draft.
    pub version: i32,
    pub diagnostics: Vec<Diagnostic>,
}

/// Handle a `publishDiagnostics` notification. Ignore other messages, unknown
/// documents, and versions that do not match the synchronized document.
/// Missing and null versions refer to the current synchronized snapshot.
/// Convert UTF-16 ranges there using stored lines for attached explicit text
/// and protocol line endings otherwise. Then map both ends into the draft
/// with left association, even when edits touch the range. Compose pending
/// edits once per accepted view update, not once per transaction in a batch.
/// Reject malformed data for a matching document without returning a partial
/// publication.
pub fn server_diagnostics(
    workspace: &DocumentWorkspace,
    message: &RpcMessage,
) -> Result<Option<DiagnosticPublication>, LspError> {
    let RpcMessage::Notification { method, params } = message else {
        return Ok(None);
    };
    if method != PUBLISH_METHOD {
        return Ok(None);
    }
    let params = params
        .as_ref()
        .ok_or(LspError::InvalidFormat("PublishDiagnosticsParams"))?;
    let uri = super::features::string_field(params, "uri", "PublishDiagnosticsParams.uri")?;
    let Some(file) = workspace.file(uri) else {
        return Ok(None);
    };
    if let Some(version) = params.get("version").filter(|value| !value.is_null()) {
        let version = version
            .as_i64()
            .and_then(|value| i32::try_from(value).ok())
            .ok_or(LspError::InvalidFormat("PublishDiagnosticsParams.version"))?;
        if version != file.version() {
            return Ok(None);
        }
    }
    let items =
        params
            .get("diagnostics")
            .and_then(Value::as_array)
            .ok_or(LspError::InvalidFormat(
                "PublishDiagnosticsParams.diagnostics",
            ))?;
    let mut diagnostics = Vec::with_capacity(items.len());
    if !items.is_empty() {
        let index = PositionLines::AttachedText
            .for_file(file)
            .index(file.synced());
        let changes = file.pending_desc();
        let map = |pos| {
            changes
                .map_pos(pos, Assoc::Before, MapMode::Simple)
                .expect("diagnostic offset is in the synchronized document")
        };
        for item in items {
            let range = item
                .get("range")
                .ok_or(LspError::InvalidFormat("Diagnostic.range"))?
                .try_into()?;
            let range = byte_range(&index, range)?;
            let message = super::features::string_field(item, "message", "Diagnostic.message")?;
            let severity = item
                .get("severity")
                .filter(|value| !value.is_null())
                .map(|value| {
                    value
                        .as_i64()
                        .ok_or(LspError::InvalidFormat("Diagnostic.severity"))
                })
                .transpose()?;
            diagnostics.push(Diagnostic::new(
                map(range.start)..map(range.end),
                server_severity(severity),
                message,
            ));
        }
    }
    Ok(Some(DiagnosticPublication {
        uri: uri.into(),
        version: file.version(),
        diagnostics,
    }))
}

/// One typed server diagnostic before mapping. `None` represents an omitted
/// or null severity. The message contains exact UTF-16 units.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16ServerDiagnostic {
    pub range: Range,
    /// `None` and `1` mean error, `2` means warning, and `3` means info.
    /// Other codes mean hint.
    pub severity: Option<i64>,
    pub message: Vec<u16>,
}

/// A batch for one open document's draft. Use [`batch::set_diagnostics`] on
/// that same draft and open lifetime, before the editor changes again. An
/// empty batch clears the diagnostics.
#[derive(Debug)]
pub struct Utf16DiagnosticPublication {
    target: super::Utf16DocumentId,
    edit_guard: Arc<()>,
    pub uri: String,
    /// The synchronized version that supplied the range coordinates.
    pub version: i32,
    pub diagnostics: Vec<Arc<batch::Diagnostic>>,
}

impl Utf16DiagnosticPublication {
    /// The attachment for which the ranges were resolved.
    pub fn target(&self) -> &super::Utf16DocumentId {
        &self.target
    }
    /// Recheck the captured draft after obtaining update permission. Even an
    /// edit followed by undo invalidates ranges computed before that edit.
    pub fn is_current(&self, workspace: &Utf16DocumentWorkspace) -> bool {
        workspace.file(&self.target).is_some_and(|file| {
            file.version() == self.version && Arc::ptr_eq(file.edit_guard(), &self.edit_guard)
        })
    }
}

/// Resolve a typed `textDocument/publishDiagnostics` batch. Ignore an unknown
/// URI or a version other than the current synchronized version. `None`
/// represents an omitted or null version and uses the synchronized snapshot.
///
/// Positions count UTF-16 units on stored lines, including within pairs. Map
/// both endpoints left through accepted pending changes. Reject the entire
/// batch if any position is out of bounds or any range is reversed. This
/// function does not parse JSON or change the workspace or editor.
pub fn server_diagnostics_utf16(
    workspace: &Utf16DocumentWorkspace,
    uri: &str,
    version: Option<i32>,
    items: &[Utf16ServerDiagnostic],
) -> Result<Option<Utf16DiagnosticPublication>, LspError> {
    let Some(file) = workspace.file_by_uri(uri) else {
        return Ok(None);
    };
    if version.is_some_and(|version| version != file.version()) {
        return Ok(None);
    }
    publication_utf16(file, items.iter().cloned().map(Ok)).map(Some)
}

/// Decode the original `textDocument/publishDiagnostics` parameter object.
/// Preserve exact message units, including isolated surrogates. Pass the
/// original JSON `params` object, not a scalar `Value`. On Unix,
/// `StdioTransport::next_lossless_event` supplies it for this notification.
/// Ignore unknown documents and stale versions before decoding
/// the diagnostic list. Use the same all-or-none mapping as
/// [`server_diagnostics_utf16`]. This does not publish or edit a draft.
pub fn server_diagnostics_from_json_utf16(
    workspace: &Utf16DocumentWorkspace,
    params_json: &str,
) -> Result<Option<Utf16DiagnosticPublication>, LspError> {
    const PARAMS: &str = "PublishDiagnosticsParams";
    const URI: &str = "PublishDiagnosticsParams.uri";
    const VERSION: &str = "PublishDiagnosticsParams.version";
    const ITEMS: &str = "PublishDiagnosticsParams.diagnostics";
    let raw: &RawValue =
        serde_json::from_str(params_json).map_err(|_| LspError::InvalidFormat(PARAMS))?;
    let fields = object(raw, PARAMS)?;
    let uri: String = serde_json::from_str(required(&fields, "uri", URI)?.get())
        .map_err(|_| LspError::InvalidFormat(URI))?;
    let Some(file) = workspace.file_by_uri(&uri) else {
        return Ok(None);
    };
    if let Some(version) = optional(&fields, "version") {
        let version: i32 =
            serde_json::from_str(version.get()).map_err(|_| LspError::InvalidFormat(VERSION))?;
        if version != file.version() {
            return Ok(None);
        }
    }
    let items: Vec<&RawValue> =
        serde_json::from_str(required(&fields, "diagnostics", ITEMS)?.get())
            .map_err(|_| LspError::InvalidFormat(ITEMS))?;
    publication_utf16(file, items.into_iter().map(decode_diagnostic)).map(Some)
}

fn decode_diagnostic(raw: &RawValue) -> Result<Utf16ServerDiagnostic, LspError> {
    const MESSAGE: &str = "Diagnostic.message";
    let fields = object(raw, "Diagnostic")?;
    Ok(Utf16ServerDiagnostic {
        range: range(required(&fields, "range", "Diagnostic.range")?)?,
        severity: optional(&fields, "severity")
            .map(|raw| {
                serde_json::from_str(raw.get())
                    .map_err(|_| LspError::InvalidFormat("Diagnostic.severity"))
            })
            .transpose()?,
        message: units(required(&fields, "message", MESSAGE)?, MESSAGE)?,
    })
}

fn publication_utf16(
    file: &Utf16WorkspaceFile,
    items: impl Iterator<Item = Result<Utf16ServerDiagnostic, LspError>>,
) -> Result<Utf16DiagnosticPublication, LspError> {
    let map = |at| {
        file.pending_desc()
            .map_pos(at, Assoc::Before, MapMode::Simple)
            .expect("diagnostic offset is in the synchronized document")
    };
    let diagnostics = items
        .map(|item| {
            let item = item?;
            let range = unit_range(file.synced(), item.range)?;
            Ok(Arc::new(batch::Diagnostic::new(
                map(range.start)..map(range.end),
                server_severity(item.severity),
                item.message,
            )))
        })
        .collect::<Result<_, LspError>>()?;
    Ok(Utf16DiagnosticPublication {
        target: file.active_id().clone(),
        edit_guard: file.edit_guard().clone(),
        uri: file.id().uri().into(),
        version: file.version(),
        diagnostics,
    })
}

fn server_severity(severity: Option<i64>) -> Severity {
    match severity {
        None | Some(1) => Severity::Error,
        Some(2) => Severity::Warning,
        Some(3) => Severity::Info,
        Some(_) => Severity::Hint,
    }
}
