use std::{ops::Range, sync::LazyLock};

use codemirror_state::{
    EditError,
    utf16::{EditorState, Extension, Facet, Text, UnitRange},
};

use crate::view::highlights::ecmascript_whitespace;

use super::{
    Viewport,
    decorations::{Decoration, DecorationSet, MarkDecoration},
};

static WHITESPACE: LazyLock<Facet<(), Vec<()>>> = LazyLock::new(Facet::collect);
static TRAILING: LazyLock<Facet<(), Vec<()>>> = LazyLock::new(Facet::collect);
static MARK_SPACES: LazyLock<Extension> = LazyLock::new(|| WHITESPACE.of(()));
static MARK_TRAILING: LazyLock<Extension> = LazyLock::new(|| TRAILING.of(()));

/// Install stock tab and ASCII space marks.
pub fn highlight_whitespace() -> Extension {
    MARK_SPACES.clone()
}

/// Install a separate mark for the ECMAScript whitespace suffix.
pub fn highlight_trailing_whitespace() -> Extension {
    MARK_TRAILING.clone()
}

#[derive(Debug, Default)]
pub struct WhitespaceDecorations {
    pub spaces_and_tabs: DecorationSet,
    pub trailing: DecorationSet,
}

/// Project installed whitespace marks in UTF-16 coordinates. Scan each
/// visible range and, if visible ranges differ from the viewport, up to
/// 1,000 extra units on either side within the boundary lines. Stored breaks
/// do not take part in matching; CR and LF in line content can be marked.
/// This is a fresh projection, not a cache of changes to browser marks.
pub fn whitespace_decorations(
    state: &EditorState,
    viewport: &Viewport,
) -> Result<WhitespaceDecorations, EditError> {
    let spaces = !state.facet(&WHITESPACE)?.is_empty();
    let trailing = !state.facet(&TRAILING)?.is_empty();
    if !spaces && !trailing {
        return Ok(WhitespaceDecorations::default());
    }
    let text = state.text();
    viewport.validate(text)?;
    let space = Decoration::mark(MarkDecoration::new("cm-highlightSpace"));
    let tab = Decoration::mark(MarkDecoration::new("cm-highlightTab"));
    let suffix = Decoration::mark(MarkDecoration::new("cm-trailingSpace"));
    let (mut marks, mut suffixes) = (Vec::new(), Vec::new());
    for matched in match_ranges(text, viewport) {
        let first = text.line_at(matched.start).unwrap().number;
        let last = text.line_at(matched.end).unwrap().number;
        for number in first..=last {
            let line = text.line(number).unwrap();
            let start = line.range.start.max(matched.start);
            let end = line.range.end.min(matched.end);
            let mut trailing_start = start;
            for (offset, unit) in text.iter_units(start..end)?.enumerate() {
                let at = start + offset;
                if spaces {
                    let mark = match unit {
                        32 => Some(&space),
                        9 => Some(&tab),
                        _ => None,
                    };
                    if let Some(mark) = mark {
                        marks.push(UnitRange::new(at, at + 1, mark.clone()));
                    }
                }
                if trailing && !char::from_u32(u32::from(unit)).is_some_and(ecmascript_whitespace) {
                    trailing_start = at + 1;
                }
            }
            if trailing && trailing_start < end {
                suffixes.push(UnitRange::new(trailing_start, end, suffix.clone()));
            }
        }
    }
    Ok(WhitespaceDecorations {
        spaces_and_tabs: DecorationSet::new(text, marks, false)
            .expect("valid ordered whitespace marks"),
        trailing: DecorationSet::new(text, suffixes, false)
            .expect("valid ordered trailing whitespace marks"),
    })
}

fn match_ranges(text: &Text, viewport: &Viewport) -> Vec<Range<usize>> {
    let visible = viewport.visible_ranges();
    if visible == std::slice::from_ref(&viewport.interval()) {
        return visible.to_vec();
    }
    let mut matches: Vec<Range<usize>> = Vec::new();
    for range in visible {
        let first = text.line_at(range.start).unwrap();
        let last = text.line_at(range.end).unwrap();
        let start = first.range.start.max(range.start.saturating_sub(1000));
        let end = last.range.end.min(range.end.saturating_add(1000));
        if let Some(previous) = matches.last_mut().filter(|previous| previous.end >= start) {
            previous.end = end;
        } else {
            matches.push(start..end);
        }
    }
    matches
}
