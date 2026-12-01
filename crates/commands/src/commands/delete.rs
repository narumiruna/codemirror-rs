use super::indent::Indentation;
use super::motion::{GroupStyle, group_boundary};
use super::*;
use crate::{
    Assoc, find_cluster_break,
    language::line_projection::{command_line_projection, keeps_separate_breaks},
};

fn delete_by(state: &EditorState, to: impl Fn(usize) -> usize) -> CommandResult {
    if state.read_only() {
        return Ok(None);
    }
    let source = state.text().as_str();
    let mut event = "delete.selection";
    let transaction = state.change_by_range(|selection| {
        let mut range = selection.range();
        if range.is_empty() {
            let at = range.start;
            let next = to(at);
            event = match next.cmp(&at) {
                std::cmp::Ordering::Less => "delete.backward",
                std::cmp::Ordering::Greater => "delete.forward",
                std::cmp::Ordering::Equal => return Ok(unchanged(selection)),
            };
            range = at.min(next)..at.max(next);
        }
        delete_range(source, range, selection.head())
    })?;
    Ok(finish_deletion(state, transaction, event))
}

pub(super) fn delete_range(
    source: &str,
    range: Range<usize>,
    original_head: usize,
) -> Result<RangeEdit, EditError> {
    let range = include_crlf(source, range);
    let start = range.start;
    let side = if start < original_head {
        Assoc::Before
    } else {
        Assoc::After
    };
    Ok(range_edit(
        ChangeSet::single(Change::new(range, ""))?,
        EditorSelection::cursor(start, Some(side), None, None),
    ))
}

pub(super) fn finish_deletion(
    state: &EditorState,
    transaction: Transaction,
    event: &'static str,
) -> Option<Transaction> {
    if transaction.changes().is_empty()
        || (command_line_projection(state).is_some()
            && !keeps_separate_breaks(state.text().as_str(), transaction.changes()))
    {
        return None;
    }
    let mut transaction = transaction.with_scroll_into_view().with_user_event(event);
    if event == "delete.selection" {
        transaction = transaction.with_effects([announce_selection_deleted(state)]);
    }
    Some(transaction)
}

/// Announce a completed selection deletion to the host.
pub fn announce_selection_deleted(state: &EditorState) -> crate::StateEffect {
    crate::view::ANNOUNCE.of(state.phrase("Selection deleted", &[]))
}

fn delete_character(
    state: &EditorState,
    direction: Direction,
    indent: Option<Indentation>,
) -> CommandResult {
    let projection = command_line_projection(state);
    let lines = projection.as_ref().unwrap_or(state.text());
    let source = lines.as_str();
    delete_by(state, |pos| {
        // `delete_by` expands either byte of CRLF to include the entire break.
        if inside_crlf(source, pos) {
            return match direction {
                Forward => pos + 1,
                Backward => pos - 1,
            };
        }
        let line = line_at(lines, pos);
        let local = pos - line.range.start;
        let side = match direction {
            Forward if pos == line.range.end => return pos + break_after(source, pos).len(),
            Backward if pos == line.range.start => return pos - break_before(source, pos).len(),
            Forward => Assoc::After,
            Backward => Assoc::Before,
        };
        if let Some(indent) = indent
            && (1..200).contains(&local)
        {
            let prefix = &line.text[..local];
            if prefix.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
                if prefix.ends_with('\t') {
                    return pos - 1;
                }
                let width = indent.width();
                let remainder = indent.columns(prefix) % width;
                let drop = if remainder == 0 { width } else { remainder };
                return pos
                    - prefix
                        .bytes()
                        .rev()
                        .take(drop)
                        .take_while(|&byte| byte == b' ')
                        .count();
            }
        }
        // Forward deletion includes extending characters. Backspace removes
        // them separately, except that a variation selector also takes its base.
        let cluster = |at| {
            find_cluster_break(line.text, at, side, matches!(direction, Forward))
                .expect("the caret is at a UTF-8 boundary within the line")
        };
        let mut target = cluster(local);
        if matches!(direction, Backward)
            && line.text[target..local]
                .chars()
                .any(|c| ('\u{fe00}'..='\u{fe0f}').contains(&c))
        {
            target = cluster(target);
        }
        line.range.start + target
    })
}

/// Delete each selection, or the next CodeMirror character cluster at a caret.
/// At the end of a logical line, delete only the following line break.
/// For each deletion, associate the new caret with the preceding text if the
/// deletion starts before the original head, or with the following text otherwise.
pub fn delete_char_forward(state: &EditorState) -> CommandResult {
    delete_character(state, Forward, None)
}

/// Delete each selection, or the preceding CodeMirror backspace cluster at a
/// caret, without using indent stops. At line start, delete only the line break.
/// Use the same caret association rule as [`delete_char_forward`].
pub fn delete_char_backward_strict(state: &EditorState) -> CommandResult {
    delete_character(state, Backward, None)
}

/// Backspace with the state's indent unit and tab stop width.
pub fn delete_char_backward(state: &EditorState) -> CommandResult {
    delete_char_backward_with(state, Indentation::for_state(state))
}

/// Use the supplied indent stops in leading spaces. Elsewhere, use the same
/// line-scoped cluster rules as [`delete_char_backward_strict`].
pub fn delete_char_backward_with(state: &EditorState, indent: Indentation) -> CommandResult {
    delete_character(state, Backward, Some(indent))
}

/// Delete each selection, or delete forward by a group of CodeMirror character
/// clusters on the same hard line. Skip one leading ASCII space. At the line
/// end, delete only the line break.
pub fn delete_group_forward(state: &EditorState) -> CommandResult {
    delete_by(state, |pos| {
        group_boundary(state, pos, Forward, GroupStyle::Delete)
    })
}

/// Delete each selection, or delete backward by a group of CodeMirror character
/// clusters on the same hard line. Skip one trailing ASCII space. At the line
/// start, delete only the line break.
pub fn delete_group_backward(state: &EditorState) -> CommandResult {
    delete_by(state, |pos| {
        group_boundary(state, pos, Backward, GroupStyle::Delete)
    })
}

/// Delete each selection, or delete forward by a group and its following whitespace.
pub fn delete_group_forward_win(state: &EditorState) -> CommandResult {
    delete_by(state, |pos| {
        group_boundary(state, pos, Forward, GroupStyle::Windows)
    })
}

/// Delete each selection, or delete to the start of its hard line.
/// At line start, delete the preceding line break instead.
pub fn delete_to_line_start(state: &EditorState) -> CommandResult {
    let projection = command_line_projection(state);
    let lines = projection.as_ref().unwrap_or(state.text());
    delete_by(state, |pos| {
        let start = line_at(lines, pos).range.start;
        if pos > start {
            start
        } else {
            start - break_before(lines.as_str(), start).len()
        }
    })
}

/// Delete each selection, or delete to the end of its hard line.
/// At line end, delete the following line break instead.
pub fn delete_to_line_end(state: &EditorState) -> CommandResult {
    let projection = command_line_projection(state);
    let lines = projection.as_ref().unwrap_or(state.text());
    delete_by(state, |pos| {
        let end = line_at(lines, pos).range.end;
        if pos < end {
            end
        } else {
            end + break_after(lines.as_str(), end).len()
        }
    })
}

/// Remove trailing whitespace on all lines, including the last line.
pub fn delete_trailing_whitespace(state: &EditorState) -> CommandResult {
    if state.read_only() {
        return Ok(None);
    }
    let projection = command_line_projection(state);
    let lines = projection.as_ref().unwrap_or(state.text());
    let mut pos = 0;
    let mut changes = Vec::new();
    for chunk in lines.iter() {
        if !matches!(chunk, "\n" | "\r\n") {
            let from = pos + chunk.trim_end_matches(space).len();
            let to = pos + chunk.len();
            if from < to {
                changes.push(Change::new(from..to, ""));
            }
        }
        pos += chunk.len();
    }
    let changes = ChangeSet::new(changes)?;
    if changes.is_empty()
        || (projection.is_some() && !keeps_separate_breaks(state.text().as_str(), &changes))
    {
        return Ok(None);
    }
    Ok(Some(Transaction::new(changes).with_user_event("delete")))
}
