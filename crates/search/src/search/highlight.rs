use crate::{
    EditError, EditorState, RangeSet,
    view::{MarkDecoration, Viewport},
};

use super::{
    Pattern, SearchLines, SearchMatches, literal_window_bytes, query_state::stored_query,
    search_panel_open, take_units,
};

const REGEXP_MARGIN: usize = 250;

/// Calculate marks for the stored query while the search panel is open.
/// The scan extends beyond visible ranges to include matches that cross an
/// edge. The margin counts CRLF as one UTF-16 unit when the query sees logical
/// line breaks. Literal margins and the left margin of a linewise regex scan
/// exclude a scalar if the margin cuts through its UTF-16 pair. A linewise
/// regex can still inspect the preceding text on that line. If its right
/// margin cuts through a pair, a statically bounded pattern sees the high
/// surrogate. Matches or captures that include only part of a scalar are
/// skipped. If the bounded matcher is unavailable, the scan still includes the
/// whole scalar. The host clips marks when drawing. Empty matches have no mark.
/// Return an error if a visible range is not valid in this state.
pub fn highlight_search_matches(
    state: &EditorState,
    viewport: &Viewport,
) -> Result<RangeSet<MarkDecoration>, EditError> {
    let text = state.text();
    let parts = viewport.visible_ranges();
    if parts
        .iter()
        .any(|range| !text.is_valid_range(range.clone()))
    {
        return Err(EditError::InvalidRange);
    }
    if !search_panel_open(state) {
        return Ok(RangeSet::empty());
    }
    let Some(query) = stored_query(state) else {
        return Ok(RangeSet::empty());
    };
    let Ok(pattern) = query.pattern() else {
        return Ok(RangeSet::empty());
    };
    let source = text.as_str();
    let line_policy = |range| SearchLines::for_scan(text, &range, Some(state));
    let mut marks = Vec::new();
    let mut parts = parts.iter().peekable();
    while let Some(part) = parts.next() {
        let mut end = part.end;
        while let Some(next) = parts.next_if(|next| {
            let gap = end..next.start;
            take_units(
                source,
                gap.clone(),
                2 * REGEXP_MARGIN - 1,
                line_policy(gap.clone()),
                false,
            ) == (gap.len(), 0)
        }) {
            end = next.end;
        }
        let lines = line_policy(part.start..end);
        let start = part.start - margin_bytes(source, 0..part.start, pattern, lines, true).0;
        let (right, split_right) = margin_bytes(source, end..source.len(), pattern, lines, false);
        let mut cursor = query.cursor_in(text, start..end + right, pattern, Some(state));
        if split_right && let SearchMatches::RegExp(cursor) = &mut cursor {
            cursor.limit_to_high_surrogate(query.search(), !query.options().case_sensitive);
        }
        for found in cursor {
            if found.range.is_empty() {
                continue;
            }
            let selected = state
                .selection()
                .ranges()
                .iter()
                .any(|range| range.range() == found.range);
            let class = if selected {
                "cm-searchMatch cm-searchMatch-selected"
            } else {
                "cm-searchMatch"
            };
            marks.push(MarkDecoration::new(class).range(found.range)?);
        }
    }
    // Wide literal margins can overlap even after merging nearby visible ranges.
    Ok(RangeSet::of(marks, true).expect("all search marks have nonempty ranges"))
}

fn margin_bytes(
    source: &str,
    range: std::ops::Range<usize>,
    pattern: &Pattern,
    lines: SearchLines,
    left: bool,
) -> (usize, bool) {
    match pattern {
        Pattern::Literal(literal) => (
            literal_window_bytes(source, range, literal.units, lines, left),
            false,
        ),
        Pattern::RegExp(regexp) if left && !regexp.is_multiline() => {
            // The pinned linewise cursor advances a low-surrogate start to
            // the end of the scalar. Its input still starts at the line start.
            (
                literal_window_bytes(source, range, REGEXP_MARGIN, lines, left),
                false,
            )
        }
        Pattern::RegExp(regexp) => {
            let (bytes, extra) = take_units(source, range, REGEXP_MARGIN, lines, left);
            (bytes, !regexp.is_multiline() && extra != 0)
        }
    }
}
