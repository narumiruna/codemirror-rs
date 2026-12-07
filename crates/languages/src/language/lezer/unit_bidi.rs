use std::ops::Range;

use crate::{
    EditError,
    language::{BidiIsolateOptions, unit_language},
    utf16::{Direction as CursorDirection, EditorState, RangeSet, Text, UnitRange},
    view::{MarkDecoration, bidi::Direction},
};

use super::{ISOLATE, Isolation};

/// Plan inclusive bidi isolation marks from the active lossless LR tree.
/// Visible ranges must be ordered, disjoint, and in bounds. All positions
/// count UTF-16 units. Marks use whole published nodes, including token
/// overrun; the host measures the view and renders them.
pub fn unit_bidi_isolate_marks(
    state: &EditorState,
    visible: &[Range<usize>],
    options: BidiIsolateOptions,
) -> Result<RangeSet<MarkDecoration>, EditError> {
    let text = state.text();
    if visible
        .iter()
        .any(|r| r.start > r.end || r.end > text.len())
        || visible.windows(2).any(|pair| pair[0].end > pair[1].start)
    {
        return Err(EditError::InvalidRange);
    }
    let wrapper =
        crate::language::yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16(state)?;
    let syntax;
    let root = if let Some(wrapper) = &wrapper {
        super::UnitNode::frontmatter(wrapper)
    } else {
        syntax = unit_language::syntax(state)?;
        let Some(syntax) = &syntax else {
            return Ok(RangeSet::empty());
        };
        syntax.unit_root()
    };
    let clipped;
    let visible = if options.always_isolate
        || options.text_direction == Direction::Rtl
        || options.per_line_text_direction
    {
        visible
    } else {
        clipped = rtl_fragments(text, visible);
        if clipped.is_empty()
            || !text
                .cursor(CursorDirection::Forward)
                .any(|line| rtl_line(&line))
        {
            return Ok(RangeSet::empty());
        }
        &clipped
    };
    // Stock tree iteration enters replacement mounts, not overlays.
    let mark = MarkDecoration::new("cm-iso").with_inclusive_edges(true, true);
    let mut marks = Vec::new();
    let mut pending = Vec::new();
    for fragment in visible {
        pending.push(root);
        while let Some(node) = pending.pop() {
            let range = node.range();
            if range.start > fragment.end || range.end < fragment.start {
                continue;
            }
            if !range.is_empty()
                && let Some(Some(isolation)) = node.syntax().prop(&ISOLATE)
            {
                let direction = match isolation {
                    Isolation::Auto => None,
                    Isolation::Ltr => Some(Direction::Ltr),
                    Isolation::Rtl => Some(Direction::Rtl),
                };
                marks.push(UnitRange::new(
                    range.start,
                    range.end,
                    mark.clone().with_bidi_direction(direction),
                ));
            }
            pending.extend(node.children().rev());
        }
    }
    // A nested node can touch two fragments. Sort instead of rejecting the
    // out-of-order insertion when a later fragment revisits its parent.
    Ok(RangeSet::of(marks, true).expect("valid published isolation marks"))
}

fn rtl_line(line: &Text) -> bool {
    line.len() <= 4096
        && line
            .iter_units(0..line.len())
            .expect("whole line")
            .any(|unit| matches!(unit, 0x590..=0x5f4 | 0x600..=0x8ac | 0xfb50..=0xfdff))
}

fn rtl_fragments(text: &Text, visible: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut result: Vec<Range<usize>> = Vec::new();
    let mut cursor = text.cursor(CursorDirection::Forward);
    let mut start = 0;
    for range in visible {
        let mut from = range.start;
        if let Some(previous) = result.last().filter(|last| last.end > from) {
            from = previous.end;
            if from >= range.end {
                continue;
            }
        }
        let end = start + cursor.value().len();
        if end < from {
            cursor.next_with_skip((from - end) as isize);
            start = from;
        }
        loop {
            let end = start + cursor.value().len();
            if !cursor.line_break() && rtl_line(cursor.value()) {
                let to = end.min(range.end);
                if let Some(last) = result
                    .last_mut()
                    .filter(|last| start.saturating_sub(last.end) < 10)
                {
                    last.end = to;
                } else {
                    result.push(start..to);
                }
            }
            if end >= range.end || cursor.next().is_none() {
                break;
            }
            start = end;
        }
    }
    result
}
