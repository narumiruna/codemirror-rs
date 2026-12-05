use serde_json::{Value, json};

use crate::{ChangeSet, Text, utf16};

use super::{LspError, PositionIndex, Range, position::unit_position};

// @codemirror/lsp-client 6.3.1 uses a full update below this document size.
const FULL_SYNC_LIMIT: usize = 1024;

/// The server's `textDocumentSync` change mode.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SyncKind {
    #[default]
    None,
    Full,
    Incremental,
}

impl SyncKind {
    /// Read the change mode from `InitializeResult.capabilities`. Accept only
    /// absent or explicit `utf-16` position encoding. The upstream default
    /// does not advertise `general.positionEncodings`.
    pub fn from_server_capabilities(capabilities: &Value) -> Result<Self, LspError> {
        let object = capabilities
            .as_object()
            .ok_or(LspError::InvalidFormat("ServerCapabilities"))?;
        if let Some(encoding) = object.get("positionEncoding") {
            let encoding = encoding
                .as_str()
                .ok_or(LspError::InvalidFormat("positionEncoding"))?;
            if encoding != "utf-16" {
                return Err(LspError::UnsupportedPositionEncoding(encoding.into()));
            }
        }
        let sync = object.get("textDocumentSync");
        let change = match sync {
            Some(Value::Object(options)) => options.get("change"),
            _ => sync,
        };
        match change {
            None | Some(Value::Null) => Ok(Self::None),
            Some(change) => match change.as_u64() {
                Some(0) => Ok(Self::None),
                Some(1) => Ok(Self::Full),
                Some(2) => Ok(Self::Incremental),
                _ => Err(LspError::InvalidFormat("textDocumentSync")),
            },
        }
    }
}

/// Build a `textDocument/didChange` notification for a change set against
/// `before`. Supply the document version after the change.
///
/// Like upstream, send full text for a small result or in full sync mode.
/// Otherwise group adjacent changes and send ranges from right to left, so the
/// receiver can apply them in order without rebasing the original coordinates.
/// If an edit splits CRLF and has no LSP range, send full text instead.
/// Return no notification for an empty set or disabled sync.
pub fn did_change(
    uri: &str,
    version: i32,
    before: &Text,
    changes: &ChangeSet,
    sync: SyncKind,
) -> Result<Option<Value>, LspError> {
    did_change_with_editor_draft(uri, version, before, changes, sync, None)
}

/// One protocol content change. `None` for `range` replaces the full text.
/// The payload contains original UTF-16 units, not a JSON string.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16ContentChange {
    pub range: Option<Range>,
    pub text: Vec<u16>,
}

/// Prepare sync content for an accepted lossless edit. Return no events when
/// sync is disabled or the edit is empty. Full mode and incremental results
/// shorter than 1,024 units replace the document. Otherwise return grouped
/// edits in reverse order, with positions in the starting document.
///
/// A stored break emits LF. Content CR, LF, and lone surrogates are unchanged.
/// This function does not encode JSON, assign a version, or send a request.
pub fn content_changes_utf16(
    before: &utf16::Text,
    changes: &utf16::ChangeSet,
    sync: SyncKind,
) -> Result<Vec<Utf16ContentChange>, LspError> {
    if sync == SyncKind::None || changes.is_empty() {
        return Ok(Vec::new());
    }
    if changes.length() != before.len() {
        return Err(LspError::InvalidChangeSet);
    }
    if sync == SyncKind::Full || changes.new_length() < FULL_SYNC_LIMIT {
        let after = changes
            .apply(before)
            .map_err(|_| LspError::InvalidChangeSet)?;
        return Ok(vec![Utf16ContentChange {
            range: None,
            text: after.to_units(),
        }]);
    }
    let position = |at| unit_position(before, at)?.ok_or(LspError::InvalidChangeSet);
    let mut events = Vec::new();
    for (range, _, inserted) in changes.iter_changes(false) {
        events.push(Utf16ContentChange {
            range: Some(Range {
                start: position(range.start)?,
                end: position(range.end)?,
            }),
            text: inserted.to_units(),
        });
    }
    events.reverse();
    Ok(events)
}

pub(super) fn did_change_with_editor_draft(
    uri: &str,
    version: i32,
    before: &Text,
    changes: &ChangeSet,
    sync: SyncKind,
    editor_draft: Option<&Text>,
) -> Result<Option<Value>, LspError> {
    if sync == SyncKind::None || changes.is_empty() {
        return Ok(None);
    }
    changes
        .check(before)
        .map_err(|_| LspError::InvalidChangeSet)?;
    let mut parts = Vec::new();
    let mut end = 0;
    let source = before.as_str();
    for (range, insert) in changes.changes() {
        parts.extend([&source[end..range.start], insert]);
        end = range.end;
    }
    parts.push(&source[end..]);

    let full = || vec![json!({"text": parts.concat()})];
    // Size comes from the new draft, but ranges use the last synced snapshot.
    let small = || match editor_draft.filter(|draft| draft.has_explicit_lines()) {
        Some(draft) => is_small_logical(draft),
        None => is_small_protocol(&parts),
    };
    let events = if sync == SyncKind::Full || small() {
        full()
    } else {
        let positions = if editor_draft.is_some() && before.has_explicit_lines() {
            PositionIndex::from_logical_lines(before)
        } else {
            PositionIndex::new(before)
        };
        match incremental_events(&positions, changes) {
            Ok(events) => events,
            Err(LspError::InvalidByteOffset(_)) => full(),
            Err(error) => return Err(error),
        }
    };
    Ok(Some(json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": {"uri": uri, "version": version},
            "contentChanges": events,
        },
    })))
}

fn incremental_events(
    positions: &PositionIndex<'_>,
    changes: &ChangeSet,
) -> Result<Vec<Value>, LspError> {
    let mut events = Vec::new();
    let mut changes = changes.changes().peekable();
    while let Some((range, text)) = changes.next() {
        let mut end = range.end;
        let mut inserted = text.to_owned();
        while let Some((range, text)) = changes.next_if(|(range, _)| range.start == end) {
            end = range.end;
            inserted.push_str(text);
        }
        let range = Range {
            start: positions.position(range.start)?,
            end: positions.position(end)?,
        };
        events.push(json!({"range": range.to_json(), "text": inserted}));
    }
    events.reverse();
    Ok(events)
}

fn is_small_logical(text: &Text) -> bool {
    let mut remaining = FULL_SYNC_LIMIT;
    let mut cursor = text.cursor();
    while let Some(part) = cursor.next() {
        // Only a stored line ending counts as one unit. CR and LF in line
        // content each count, even if flattening the document puts them together.
        remaining -= if cursor.line_break() {
            1
        } else {
            part.encode_utf16().take(remaining).count()
        };
        if remaining == 0 {
            return false;
        }
    }
    true
}

fn is_small_protocol(parts: &[&str]) -> bool {
    // In raw protocol text, every CRLF counts as one line break.
    let mut units = 0;
    let mut prev_cr = false;
    for ch in parts.iter().flat_map(|part| part.chars()) {
        if !(prev_cr && ch == '\n') {
            units += ch.len_utf16();
            if units >= FULL_SYNC_LIMIT {
                return false;
            }
        }
        prev_cr = ch == '\r';
    }
    true
}
