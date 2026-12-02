//! Block-level coordinate lookup from CodeMirror view 6.44.0.
//! See `docs/licenses/codemirror-view.txt` for the upstream MIT notice.

use std::ops::Range;

use crate::{Assoc, EditorState, LINE_SEPARATOR, Text, find_column};

use super::{super::Viewport, VerticalHit};

/// Measurements in client units. `document_top` is the client Y coordinate
/// after the content's top padding. `document_height` excludes both paddings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitTestMetrics {
    pub content_left: f64,
    pub document_top: f64,
    pub document_height: f64,
    pub text_height: f64,
    pub default_line_height: f64,
    pub default_character_width: f64,
    /// Estimated columns per wrapped row. This can be fractional. Use `None`
    /// when wrapping is off.
    pub wrap_column: Option<f64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HitTestBlockKind {
    Text,
    Widget,
}

/// A single text or widget block, not a composite line block. Offsets are
/// UTF-8 bytes. The vertical edges are relative to `document_top`.
#[derive(Clone, Debug, PartialEq)]
pub struct HitTestBlock {
    pub range: Range<usize>,
    pub top: f64,
    pub bottom: f64,
    pub kind: HitTestBlockKind,
}

/// Geometry for the current document and viewport snapshot.
pub trait HitTestGeometry {
    fn metrics(&self) -> HitTestMetrics;

    /// Return the block at a Y offset relative to `document_top`.
    fn block_at_height(&self, offset: f64) -> Option<HitTestBlock>;

    /// Raw text bounds, before caret or bidi adjustment. Return the client Y
    /// of the top for `After` (at a block's start) or the bottom for `Before`
    /// (at its end). Return `None` if the edge is not measured.
    fn text_edge(&self, position: usize, assoc: Assoc) -> Option<f64>;

    /// Resolve a point in a measured text block using shaped inline geometry.
    /// Receive the original client point, even after a vertical scan. Do not
    /// skip atomic ranges here.
    fn hit_test_inline(&self, block: &HitTestBlock, point: [f64; 2]) -> Option<VerticalHit>;
}

/// Find a caret and its association for a client point.
///
/// Above or below the document, return the nearest document endpoint. For an
/// in-document point, `scan` can skip widgets and text padding (`Before` scans
/// up, `After` scans down). Without a scan, a widget chooses its start or end
/// at its vertical midpoint. Blocks outside the enclosing viewport interval
/// give no precise hit; imprecise hits use widget edges or estimate text
/// columns from tab stops and clusters. A host can use this as the block-level
/// part of [`super::VerticalGeometry::hit_test`].
///
/// Return `None` for invalid input or geometry, an estimate that cannot be
/// expressed as a UTF-8 caret, or a missing required measurement or hit. This
/// does not shape text or handle inline widgets, atomic ranges, or dispatch.
pub fn pos_at_coords(
    state: &EditorState,
    viewport: &Viewport,
    point: [f64; 2],
    precise: bool,
    scan: Option<Assoc>,
    geometry: &(impl HitTestGeometry + ?Sized),
) -> Option<VerticalHit> {
    let metrics = geometry.metrics();
    let text = state.text();
    let viewport = viewport.interval();
    if !valid_range(text, &viewport)
        || !point.into_iter().all(f64::is_finite)
        || !metrics.content_left.is_finite()
        || !metrics.document_top.is_finite()
        || metrics
            .wrap_column
            .is_some_and(|n| !n.is_finite() || n < 0.0)
        || ![
            metrics.document_height,
            metrics.text_height,
            metrics.default_line_height,
            metrics.default_character_width,
        ]
        .into_iter()
        .all(|n| n.is_finite() && n >= 0.0)
    {
        return None;
    }

    let hit = |position, assoc| Some(VerticalHit { position, assoc });
    let mut offset = point[1] - metrics.document_top;
    let block = loop {
        if !offset.is_finite() {
            return None;
        }
        if offset < 0.0 {
            return hit(0, Assoc::After);
        }
        if offset > metrics.document_height {
            return hit(text.len(), Assoc::Before);
        }
        let block = geometry.block_at_height(offset)?;
        if !valid_range(text, &block.range)
            || !block.top.is_finite()
            || !block.bottom.is_finite()
            || !(block.top..=block.bottom).contains(&offset)
        {
            return None;
        }
        let Some(scan) = scan else { break block };
        let up = scan == Assoc::Before;
        if block.kind == HitTestBlockKind::Text {
            let client_y = offset + metrics.document_top;
            let (position, side, beyond) = if up {
                (
                    block.range.start,
                    Assoc::After,
                    block.range.end < viewport.start,
                )
            } else {
                (
                    block.range.end,
                    Assoc::Before,
                    block.range.start > viewport.end,
                )
            };
            if beyond {
                break block;
            }
            if let Some(edge) = geometry.text_edge(position, side) {
                if !edge.is_finite() || !client_y.is_finite() {
                    return None;
                }
                if (up && edge <= client_y) || (!up && edge >= client_y) {
                    break block;
                }
            }
        }
        let half_line = metrics.text_height / 2.0;
        let next = if up {
            block.top - half_line
        } else {
            block.bottom + half_line
        };
        if (up && next >= offset) || (!up && next <= offset) {
            return None;
        }
        offset = next;
    };

    if viewport.start >= block.range.end || viewport.end <= block.range.start {
        if precise {
            return None;
        }
        if block.kind == HitTestBlockKind::Text {
            let position = estimate_position(state, &block, point, metrics)?;
            let assoc = if position == block.range.start {
                Assoc::After
            } else {
                Assoc::Before
            };
            return hit(position, assoc);
        }
    }
    if block.kind == HitTestBlockKind::Widget {
        if offset < (block.top + block.bottom) / 2.0 {
            hit(block.range.start, Assoc::After)
        } else {
            hit(block.range.end, Assoc::Before)
        }
    } else {
        geometry.hit_test_inline(&block, point).filter(|hit| {
            (block.range.start..=block.range.end).contains(&hit.position)
                && valid_position(text, hit.position)
        })
    }
}

fn estimate_position(
    state: &EditorState,
    block: &HitTestBlock,
    [x, y]: [f64; 2],
    metrics: HitTestMetrics,
) -> Option<usize> {
    // The pin multiplies by the character width and rounds ties towards +infinity.
    let horizontal = (x - metrics.content_left) * metrics.default_character_width;
    let floor = horizontal.floor();
    let mut column = if horizontal - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    };
    if let Some(wrap_column) = metrics.wrap_column
        && block.bottom - block.top > metrics.default_line_height * 1.5
    {
        // Use the original client Y, not the document-relative scan offset.
        let row = ((y - block.top - (metrics.default_line_height - metrics.text_height) * 0.5)
            / metrics.text_height)
            .floor();
        column += row * wrap_column;
    }
    if !column.is_finite() {
        return None;
    }
    let text = state.text();
    let mut content = state.slice_doc(block.range.clone())?;
    if !text.has_explicit_lines()
        && content.contains('\r')
        && state
            .context()
            .facet(&LINE_SEPARATOR)
            .ok()?
            .as_deref()
            .is_none_or(str::is_empty)
    {
        content = content.replace('\r', "\n");
    }
    // Column stops are integers. A fractional target uses the next stop.
    let end = find_column(&content, column.ceil() as usize, state.tab_size(), false)?;
    // sliceDoc renders stored line breaks with the configured separator. The
    // pin adds the offset in this rendered slice to the logical document offset.
    // Map that logical position back to bytes, not to a rendered slice byte index.
    byte_after_units(
        text,
        block.range.start,
        content[..end].encode_utf16().count(),
    )
}

fn byte_after_units(text: &Text, mut byte: usize, mut units: usize) -> Option<usize> {
    let mut cursor = text.cursor_range(byte, text.len())?;
    while units > 0 {
        let chunk = cursor.next()?;
        if cursor.line_break() {
            units -= 1;
            byte += chunk.len();
        } else {
            for ch in chunk.chars() {
                units = units.checked_sub(ch.len_utf16())?;
                byte += ch.len_utf8();
                if units == 0 {
                    break;
                }
            }
        }
    }
    Some(byte)
}

fn valid_range(text: &Text, range: &Range<usize>) -> bool {
    range.start <= range.end && valid_position(text, range.start) && valid_position(text, range.end)
}

fn valid_position(text: &Text, position: usize) -> bool {
    text.is_char_boundary(position) && !text.splits_raw_crlf(position)
}
