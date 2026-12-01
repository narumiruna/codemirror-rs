use std::ops::Range;

use crate::{ConfigurationError, EditError, EditorState};

use super::{Side, get_chunks};

/// Stock paint data for the changed lines of one side of a merge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergeChangePaint {
    /// `A` contains deleted text. `B` contains inserted text.
    pub side: Side,
    /// Line-aligned UTF-8 byte ranges for the deleted or inserted block marks.
    pub blocks: Vec<Range<usize>>,
    /// UTF-8 byte starts for changed-line backgrounds and gutter markers.
    /// A changed final empty line has its start at the document length.
    pub lines: Vec<usize>,
    /// Changed spans of text. Each span is within one logical line.
    pub text: Vec<Range<usize>>,
}

/// Plan stock block-style merge paint for an editor with an active merge.
///
/// The viewport selects intersecting chunks, not individual visible lines;
/// the result can include lines outside it. `highlight_changes` enables the
/// fine-grained text marks. The host can paint the line starts in its gutter
/// or omit gutter markers. This does not include deletion widgets, spacers,
/// or inline overrides. See [`super::inline_merge_chunk`] for inline paint.
pub fn merge_change_paint(
    state: &EditorState,
    viewport: Range<usize>,
    highlight_changes: bool,
) -> Result<Option<MergeChangePaint>, EditError> {
    let Some((chunks, side)) = get_chunks(state)? else {
        return Ok(None);
    };
    let doc = state.text();
    if !doc.is_valid_range(viewport.clone()) {
        return Err(EditError::InvalidRange);
    }
    let mut result = MergeChangePaint {
        side,
        blocks: Vec::new(),
        lines: Vec::new(),
        text: Vec::new(),
    };
    for chunk in chunks.iter() {
        let range = chunk.range(side);
        if range.start >= viewport.end {
            break;
        }
        if range.is_empty() || range.end <= viewport.start {
            continue;
        }
        let mut changes = chunk
            .absolute_changes()
            .map(|change| match side {
                Side::A => change.a,
                Side::B => change.b,
            })
            .peekable();
        let first = doc
            .line_at(range.start)
            .ok_or(ConfigurationError::InvalidFieldData)?
            .number;
        let end = if range.end == doc.len() {
            doc.line_count()
        } else {
            doc.line_at(range.end)
                .ok_or(ConfigurationError::InvalidFieldData)?
                .number
                - 1
        };
        for number in first..=end {
            let line = doc
                .line(number)
                .ok_or(ConfigurationError::InvalidFieldData)?;
            // A block ending at LF/CRLF does not include the next line.
            // A changed final empty line is handled separately.
            if line.range.start >= range.end {
                break;
            }
            result.lines.push(line.range.start);
            if highlight_changes {
                while let Some(change) = changes.peek() {
                    let start = line.range.start.max(change.start);
                    let end = line.range.end.min(change.end);
                    if start < end {
                        result.text.push(start..end);
                    }
                    if change.end >= line.range.end {
                        break;
                    }
                    changes.next();
                }
            }
        }
        if range.end == doc.len() && chunk.terminal_line == Some(side) {
            result.lines.push(range.end);
        }
        result.blocks.push(range);
    }
    Ok(Some(result))
}
