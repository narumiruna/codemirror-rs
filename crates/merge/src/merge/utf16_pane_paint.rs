use std::ops::Range;

use crate::{ConfigurationError, EditError};

use super::{Side, Utf16MergeSession};

/// Stock change decorations and gutter markers for one lossless merge pane.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Utf16MergePanePaint {
    /// Side A uses deletion blocks (`del`) and the deletion gutter color.
    /// Side B uses insertion blocks (`ins`) and the insertion gutter color.
    pub side: Side,
    /// Whole changed blocks in UTF-16 units. An end can be `doc.len() + 1`
    /// for the virtual final break. Clip it to EOF before slicing text.
    pub blocks: Vec<Range<usize>>,
    /// Starts of changed stored lines, including a changed final blank line.
    pub lines: Vec<usize>,
    /// Fine-grained UTF-16 marks within stored lines. Excludes stored breaks
    /// but can include literal CR or LF units in line content.
    pub text: Vec<Range<usize>>,
    /// Starts for stock changed-line gutter markers. Both sides use the same
    /// marker with no glyph. Empty when the gutter is disabled.
    pub gutter: Vec<usize>,
}

impl Utf16MergeSession {
    /// Plan stock block paint and gutter markers for this pane's current chunks.
    /// Select nonempty chunk sides with `start < viewport.end` and
    /// `end > viewport.start`. Include the whole selected block and all its
    /// line starts, even outside the viewport. A point strictly inside a
    /// chunk selects it. `highlight_changes` controls only fine-grained marks.
    ///
    /// The viewport uses in-bounds UTF-16 units, including offsets inside
    /// surrogate pairs. Reversed or out-of-bounds viewports give
    /// [`EditError::InvalidRange`]. This is a decoration plan, not a list of
    /// visible rows. Collapse widgets, spacers, and revert controls do not
    /// contribute to it. There are no unified deletion-widget markers.
    pub fn plan_pane_paint(
        &self,
        side: Side,
        viewport: Range<usize>,
        highlight_changes: bool,
        gutter: bool,
    ) -> Result<Utf16MergePanePaint, EditError> {
        let doc = self.state(side).text();
        if viewport.start > viewport.end || viewport.end > doc.len() {
            return Err(EditError::InvalidRange);
        }
        let mut paint = Utf16MergePanePaint {
            side,
            blocks: Vec::new(),
            lines: Vec::new(),
            text: Vec::new(),
            gutter: Vec::new(),
        };
        let invalid = ConfigurationError::InvalidFieldData;
        for chunk in self.chunks() {
            let range = chunk.range(side);
            if range.start >= viewport.end {
                break;
            }
            if range.is_empty() || range.end <= viewport.start {
                continue;
            }
            let first = doc.line_at(range.start).ok_or(invalid)?.number;
            let last = doc.line_at(chunk.end(side)).ok_or(invalid)?.number;
            let mut spans = chunk
                .absolute_changes()
                .map(|change| match side {
                    Side::A => change.a,
                    Side::B => change.b,
                })
                .peekable();
            for number in first..=last {
                let line = doc.line(number).ok_or(invalid)?.range;
                paint.lines.push(line.start);
                if highlight_changes {
                    while let Some(span) = spans.peek() {
                        let start = line.start.max(span.start);
                        let end = line.end.min(span.end);
                        if start < end {
                            paint.text.push(start..end);
                        }
                        if span.end >= line.end {
                            break;
                        }
                        spans.next();
                    }
                }
            }
            paint.blocks.push(range);
        }
        if gutter {
            paint.gutter.clone_from(&paint.lines);
        }
        Ok(paint)
    }
}
