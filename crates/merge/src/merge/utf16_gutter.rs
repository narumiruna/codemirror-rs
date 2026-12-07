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
/// These are marker candidates, not laid-out rows. Use
/// [`unified_merge_measured_gutter_utf16`] to account for collapsed or split
/// lines and the measured heights of deletion widgets.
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
    if !merge.config().gutter.unwrap_or(true) {
        return Ok(Some(markers));
    }
    let allow_inline_diffs =
        allow_inline_diffs || merge.config().allow_inline_diffs.unwrap_or(false);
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

/// A measured block that can receive a stock unified merge gutter marker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Utf16MergeGutterBlockKind {
    /// The first visible text block of a line, including all its wraps.
    Text,
    /// A visible unified deletion widget, even if its height is zero.
    DeletionWidget,
}

/// One block supplied by the host after it lays out the current draft.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Utf16MergeGutterBlock {
    pub kind: Utf16MergeGutterBlockKind,
    /// UTF-16 start of the text block or widget anchor.
    pub position: usize,
    /// Top relative to the document, excluding top padding.
    pub top: f64,
    pub height: f64,
}

/// Draft viewport and host measurements in one consistent layout unit.
#[derive(Clone, Debug)]
pub struct Utf16MergeGutterGeometry<'a> {
    /// UTF-16 viewport of the measured layout.
    pub viewport: Range<usize>,
    /// Distance from the gutter's top to the document's top.
    pub top_padding: f64,
    /// Blocks in visual order. Omit hidden blocks and unrelated widgets.
    /// For a line split by block widgets, supply only its first text block,
    /// but keep all visible deletion widgets. Their positions can coincide.
    /// `top` must account for all preceding blocks, even omitted ones.
    pub blocks: &'a [Utf16MergeGutterBlock],
}

/// One laid-out row in the stock unified merge gutter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Utf16MergeGutterRow {
    pub marker: Utf16UnifiedMergeGutterMarker,
    pub height: f64,
    /// Space above this row, measured from the preceding marker's bottom
    /// (or the top of the gutter for the first marker).
    pub above: f64,
}

/// Plan the stock gutter rows for the viewport's measured blocks. Reuse the
/// draft state with new geometry after a layout-only change, such as opening
/// a deletion gap. This query does not measure, draw, or install a gutter.
/// Use the same `allow_inline_diffs` as the deletion and text plans.
/// Return `None` without unified merge. Invalid positions or non-finite
/// measurements, negative heights, and negative padding give `InvalidRange`.
pub fn unified_merge_measured_gutter_utf16(
    state: &EditorState,
    geometry: Utf16MergeGutterGeometry<'_>,
    allow_inline_diffs: bool,
) -> Result<Option<Vec<Utf16MergeGutterRow>>, EditError> {
    let Some(markers) = unified_merge_gutter_utf16(state, geometry.viewport, allow_inline_diffs)?
    else {
        return Ok(None);
    };
    if !geometry.top_padding.is_finite() || geometry.top_padding < 0.0 {
        return Err(EditError::InvalidRange);
    }
    let mut rows = Vec::new();
    let mut bottom = -geometry.top_padding;
    for block in geometry.blocks {
        let end = block.top + block.height;
        if block.position > state.text().len() || !end.is_finite() || block.height < 0.0 {
            return Err(EditError::InvalidRange);
        }
        let widget = block.kind == Utf16MergeGutterBlockKind::DeletionWidget;
        let start = markers.partition_point(|marker| marker.position < block.position);
        if let Some(&marker) = markers[start..]
            .iter()
            .take_while(|marker| marker.position == block.position)
            .find(|marker| (marker.kind == UnifiedMergeGutterKind::DeletedBlock) == widget)
        {
            let above = block.top - bottom;
            if !above.is_finite() {
                return Err(EditError::InvalidRange);
            }
            rows.push(Utf16MergeGutterRow {
                marker,
                height: block.height,
                above,
            });
            bottom = end;
        }
    }
    Ok(Some(rows))
}
