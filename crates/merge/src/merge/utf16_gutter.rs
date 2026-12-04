//! Headless gutter rows for lossless unified merge.

use std::ops::Range;

use crate::{ConfigurationError, EditError, utf16::EditorState};

use super::{Side, UnifiedMergeGutterKind, unified_merge_state_utf16, utf16_inline::inline_chunk};

/// One widget or text row in the lossless unified merge gutter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Utf16UnifiedMergeGutterMarker {
    /// UTF-16 start of the draft line or anchor of the deletion widget.
    pub position: usize,
    pub kind: UnifiedMergeGutterKind,
}

/// Plan gutter markers for the given draft viewport. Include widgets at
/// either endpoint. At the same position, put a widget before the text line.
/// Text markers need a chunk that intersects the viewport. Use the same
/// `allow_inline_diffs` setting as for the deletion block plan. The host
/// decides when to display the gutter and measures the actual rows.
/// Return `None` without unified merge, or `InvalidRange` for reversed or
/// out-of-bounds offsets. Offsets can split a surrogate pair.
pub fn unified_merge_gutter_utf16(
    state: &EditorState,
    viewport: Range<usize>,
    allow_inline_diffs: bool,
) -> Result<Option<Vec<Utf16UnifiedMergeGutterMarker>>, EditError> {
    let Some(merge) = unified_merge_state_utf16(state)? else {
        return Ok(None);
    };
    let draft = state.text();
    if viewport.start > viewport.end || viewport.end > draft.len() {
        return Err(EditError::InvalidRange);
    }
    let mut markers = Vec::new();
    let invalid = ConfigurationError::InvalidFieldData;
    for chunk in merge.chunks() {
        let range = chunk.range(Side::B);
        if range.start > viewport.end {
            break;
        }
        if range.start >= viewport.start {
            markers.push(Utf16UnifiedMergeGutterMarker {
                position: range.start,
                kind: UnifiedMergeGutterKind::DeletedBlock,
            });
        }
        if range.start >= viewport.end || range.end <= viewport.start || range.is_empty() {
            continue;
        }
        let kind = if allow_inline_diffs && inline_chunk(merge.original(), draft, chunk).is_some() {
            UnifiedMergeGutterKind::InlineChangedLine
        } else {
            UnifiedMergeGutterKind::ChangedLine
        };
        let first = draft
            .line_at(range.start.max(viewport.start))
            .ok_or(invalid)?
            .number;
        let last = draft
            .line_at(chunk.end(Side::B).min(viewport.end))
            .ok_or(invalid)?
            .number;
        for number in first..=last {
            let position = draft.line(number).ok_or(invalid)?.range.start;
            if position >= viewport.start {
                markers.push(Utf16UnifiedMergeGutterMarker { position, kind });
            }
        }
    }
    Ok(Some(markers))
}
