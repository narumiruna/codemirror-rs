use std::ops::Range;

use codemirror_language::utf16::{
    IndentContext, IndentOptions, get_indentation_with, is_indent_whitespace, syntax_bracket_gap,
    syntax_indentation, whitespace_prefix,
};
use codemirror_state::{
    Assoc, EditError,
    utf16::{EditorState, Line, Text, TransactionPlan},
};

use super::{lines::replacement, plan_with_selection};

/// Insert an indented stored break. Ask configured services, then inherit
/// the line's indentation when no column is available. Split adjacent
/// `()`, `[]`, or `{}` even without syntax. Return `None` in a read-only state.
pub fn insert_newline_and_indent(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    insert_newline_and_indent_with(state, syntax_indentation, |pos| {
        syntax_bracket_gap(state, pos)
    })
}

/// Like [`insert_newline_and_indent`], with host syntax rules. The syntax
/// column callback runs after configured services and sees simulated breaks.
/// The bracket callback may supply the same-line whitespace gap between
/// matching syntax tokens. All positions use units in the starting document.
pub fn insert_newline_and_indent_with(
    state: &EditorState,
    syntax: impl FnMut(&IndentContext<'_>, usize) -> Option<usize>,
    bracket_gap: impl FnMut(usize) -> Option<Range<usize>>,
) -> Result<Option<TransactionPlan>, EditError> {
    insert_break(state, false, syntax, bracket_gap)
}

/// Insert an indented line below the end of each selection. Do not split
/// adjacent brackets. Use configured indentation services and syntax.
/// Return `None` in a read-only state.
pub fn insert_blank_line(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    insert_blank_line_with(state, syntax_indentation)
}

/// Like [`insert_blank_line`], with a host syntax rule after the services.
pub fn insert_blank_line_with(
    state: &EditorState,
    syntax: impl FnMut(&IndentContext<'_>, usize) -> Option<usize>,
) -> Result<Option<TransactionPlan>, EditError> {
    insert_break(state, true, syntax, |_| None)
}

fn insert_break(
    state: &EditorState,
    blank_below: bool,
    mut syntax: impl FnMut(&IndentContext<'_>, usize) -> Option<usize>,
    mut bracket_gap: impl FnMut(usize) -> Option<Range<usize>>,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let text = state.text();
    let edit = state.change_by_range(|selection| {
        let mut from = selection.from();
        let mut to = selection.to();
        let line = text.line_at(from).ok_or(EditError::InvalidSelection)?;
        let explode = if !blank_below && from == to {
            between_brackets(state, &line, from, &mut bracket_gap)?
        } else {
            None
        };
        if blank_below {
            from = if to <= line.range.end {
                line.range.end
            } else {
                text.line_at(to)
                    .ok_or(EditError::InvalidSelection)?
                    .range
                    .end
            };
            to = from;
        }
        let context = IndentContext::new(
            state,
            IndentOptions {
                simulate_break: Some(from),
                simulate_double_break: explode.is_some(),
                ..IndentOptions::default()
            },
        )?;
        let column = match get_indentation_with(&context, from, &mut syntax)? {
            Some(column) => column,
            None => {
                let original = text.line_at(from).ok_or(EditError::InvalidSelection)?;
                context.count_column(&original.text.to_units(), whitespace_prefix(&original.text))
            }
        };
        if line.range.contains(&to) {
            let tail = to - line.range.start..line.text.len();
            to += line
                .text
                .iter_units(tail)?
                .take_while(|&unit| is_indent_whitespace(unit))
                .count();
        }
        let inner = context.indent_string(column);
        let insert = if let Some(gap) = explode {
            from = gap.start;
            to = gap.end;
            let outer = context
                .line_indent(line.range.start, Assoc::Before)
                .ok_or(EditError::InvalidRange)?;
            let outer = context.indent_string(outer);
            Text::from_lines(&[&[], &inner, &outer])?
        } else {
            // The pin passes the absolute position as the length of the prefix.
            if from > line.range.start
                && from - line.range.start < 100
                && line
                    .text
                    .iter_units(0..from.min(line.text.len()))?
                    .all(is_indent_whitespace)
            {
                from = line.range.start;
            }
            Text::from_lines(&[&[], &inner])?
        };
        let head = from
            .checked_add(1 + inner.len())
            .ok_or(EditError::LengthOverflow)?;
        // A crossed mapping is not a backwards directed selection. Do not
        // reorder a reversed change spec before the editor can reject it.
        if from > to {
            return Err(EditError::InvalidRange);
        }
        let range = codemirror_state::utf16::SelectionRange::new(from, to);
        replacement(state, range, insert, head)
    })?;
    Ok(Some(plan_with_selection(
        edit.changes,
        edit.selection,
        "input",
        true,
    )))
}

fn between_brackets(
    state: &EditorState,
    line: &Line,
    pos: usize,
    bracket_gap: &mut impl FnMut(usize) -> Option<Range<usize>>,
) -> Result<Option<Range<usize>>, EditError> {
    let adjacent = state.slice_doc(pos.saturating_sub(1)..(pos + 1).min(state.text().len()))?;
    if adjacent
        .windows(2)
        .any(|pair| matches!(pair, [40, 41] | [91, 93] | [123, 125]))
    {
        return Ok(Some(pos..pos));
    }
    let Some(gap) = bracket_gap(pos) else {
        return Ok(None);
    };
    if gap.start < line.range.start
        || gap.start > pos
        || gap.end < pos
        || gap.end > line.range.end
        || !state
            .text()
            .iter_units(gap.clone())?
            .all(is_indent_whitespace)
    {
        return Ok(None);
    }
    Ok(Some(gap))
}
