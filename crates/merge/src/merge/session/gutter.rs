use std::ops::Range;

use crate::{ConfigurationError, EditError, EditorState};

use super::{Side, inline::inline_chunk, unified_merge_state};

/// The stock role of a unified merge gutter marker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnifiedMergeGutterKind {
    /// The block widget above a changed or unchanged editor line.
    DeletedBlock,
    /// An editor line in a block-style chunk.
    ChangedLine,
    /// An editor line in a chunk shown inline.
    InlineChangedLine,
}

/// A marker for a widget row or editor line in the unified merge gutter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnifiedMergeGutterMarker {
    /// UTF-8 byte start of the line or the widget's anchor.
    pub position: usize,
    pub kind: UnifiedMergeGutterKind,
}

/// Plan markers for the stock unified merge gutter in editor byte order.
/// Supply the viewport from the start of its first line to the end of its
/// last line, without its ending. A marker can be at either endpoint.
///
/// A deletion widget has a separate row before the text line at the same
/// position. Its marker remains even if the widget has no text or controls.
/// Use the same `allow_inline_diffs` option as for the deleted-block plan.
/// Return `None` without unified merge or when its gutter is disabled.
/// Return `InvalidRange` for reversed, out-of-bounds, or split UTF-8 or CRLF
/// endpoints. The host still measures and renders the rows.
pub fn unified_merge_gutter(
    state: &EditorState,
    viewport: Range<usize>,
    allow_inline_diffs: bool,
) -> Result<Option<Vec<UnifiedMergeGutterMarker>>, EditError> {
    let Some(merge) = unified_merge_state(state)?.filter(|merge| merge.gutter) else {
        return Ok(None);
    };
    let doc = state.text();
    if !doc.is_valid_range(viewport.clone())
        || doc.splits_raw_crlf(viewport.start)
        || doc.splits_raw_crlf(viewport.end)
    {
        return Err(EditError::InvalidRange);
    }
    let mut markers = Vec::new();
    for chunk in merge.chunks() {
        let range = chunk.range(Side::B);
        if range.start > viewport.end {
            break;
        }
        if range.start >= viewport.start {
            markers.push(UnifiedMergeGutterMarker {
                position: range.start,
                kind: UnifiedMergeGutterKind::DeletedBlock,
            });
        }
        // Text marks require an intersecting chunk, unlike the widget at EOF.
        if range.start >= viewport.end || range.end < viewport.start {
            continue;
        }
        if allow_inline_diffs && let Some(inline) = inline_chunk(merge.original(), doc, chunk) {
            markers.extend(
                inline
                    .lines
                    .into_iter()
                    .filter(|at| *at >= viewport.start && *at <= viewport.end)
                    .map(|position| UnifiedMergeGutterMarker {
                        position,
                        kind: UnifiedMergeGutterKind::InlineChangedLine,
                    }),
            );
        } else if !range.is_empty() {
            let end = chunk
                .content_end(doc, merge.original(), Side::B)
                .min(viewport.end);
            let first = doc
                .line_at(range.start.max(viewport.start))
                .ok_or(ConfigurationError::InvalidFieldData)?
                .number;
            let last = doc
                .line_at(end)
                .ok_or(ConfigurationError::InvalidFieldData)?
                .number;
            for number in first..=last {
                let position = doc
                    .line(number)
                    .ok_or(ConfigurationError::InvalidFieldData)?
                    .range
                    .start;
                if position >= viewport.start {
                    markers.push(UnifiedMergeGutterMarker {
                        position,
                        kind: UnifiedMergeGutterKind::ChangedLine,
                    });
                }
            }
        }
    }
    Ok(Some(markers))
}
