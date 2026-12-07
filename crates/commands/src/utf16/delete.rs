use codemirror_language::utf16::is_indent_whitespace;
use codemirror_state::{
    Assoc, CharCategory, EditError, Transaction,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, RangeEdit, SelectionRange, Text,
        TransactionPlan, count_column, find_cluster_break,
    },
};
use codemirror_view::view::utf16::{ANNOUNCE, ATOMIC_RANGES};

use crate::Indentation;

use super::group::{GroupStyle, move_group};

/// Delete each selection, or backspace from each caret using the state's
/// configured indent unit and tab size. Return `None` when read-only or
/// if there are no changes.
pub fn delete_char_backward(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    delete_char_backward_with(state, Indentation::for_utf16_state(state)?)
}

/// Backspace with the supplied indentation settings. Only use indent stops
/// within the first 199 units of leading ASCII spaces and tabs on a line.
/// Elsewhere, follow [`delete_char_backward_strict`]. Pass the host's
/// settings here to override the state's indentation facet.
pub fn delete_char_backward_with(
    state: &EditorState,
    indent: Indentation,
) -> Result<Option<TransactionPlan>, EditError> {
    delete_character(state, Assoc::Before, Some(indent))
}

/// Delete each selection, or backspace without using indent stops. At a caret,
/// use the preceding cluster break without joining extending characters to
/// their base. A BMP variation selector in the deletion also takes the preceding
/// cluster on the same line. At line start, target the preceding stored break.
/// Configured atomic ranges can extend the deletion.
pub fn delete_char_backward_strict(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    delete_character(state, Assoc::Before, None)
}

/// Delete each selection, or delete to the next cluster break from each caret,
/// including extending characters. At line end, target the following stored
/// break. Literal CR and LF are line content. Carets and endpoints can split
/// a surrogate pair. Configured atomic ranges can extend the deletion.
pub fn delete_char_forward(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    delete_character(state, Assoc::After, None)
}

/// Delete each selection, or delete the next same-category group starting at
/// each caret. Skip one leading ASCII space before choosing the category.
/// At a stored line end, target the stored break instead. The command uses
/// document order and expands deletion endpoints to atomic span edges.
pub fn delete_group_forward(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    delete_group(state, Assoc::After)
}

/// Delete each selection, or delete the preceding same-category group. See
/// [`delete_group_forward`] for whitespace and stored-break rules.
pub fn delete_group_backward(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    delete_group(state, Assoc::Before)
}

/// Delete each selection, or delete a forward group and its trailing
/// whitespace. If a caret starts in whitespace, delete only whitespace.
/// This is the Windows convention in logical document order.
pub fn delete_group_forward_win_logical(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    delete_by(state, |range| {
        Ok(move_group(state, range, Assoc::After, GroupStyle::Windows)?.head())
    })
}

/// Delete each selection, or delete to the end of its stored line. If a
/// caret is already at the line end, delete the following stored break.
pub fn delete_to_line_end(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    delete_to_line_edge(state, Assoc::After)
}

/// Delete each selection, or delete to the start of its stored line. If a
/// caret is already at the line start, delete the preceding stored break.
pub fn delete_to_line_start(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    delete_to_line_edge(state, Assoc::Before)
}

/// Delete the trailing ECMAScript whitespace from each stored line without
/// deleting its break. Retain selections by mapping them through the edits.
/// Return `None` for read-only text or if no line has trailing whitespace.
/// Does not request reveal or emit a selection-deleted announcement.
pub fn delete_trailing_whitespace(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    trailing_whitespace(state.text())
}

pub(super) fn trailing_whitespace(text: &Text) -> Result<Option<TransactionPlan>, EditError> {
    let mut start = 0;
    let mut changes = Vec::new();
    for line in text.cursor_lines() {
        let end = start + line.len();
        let mut trailing = start;
        for (index, unit) in line.iter_units(0..line.len())?.enumerate() {
            if !is_indent_whitespace(unit) {
                trailing = start + index + 1;
            }
        }
        if trailing < end {
            changes.push(Change::new(trailing..end, Text::default()));
        }
        start = end + 1;
    }
    if changes.is_empty() {
        return Ok(None);
    }
    Ok(Some(TransactionPlan {
        annotations: vec![Transaction::user_event_annotation().of("delete".into())],
        ..TransactionPlan::new(ChangeSet::of(text.len(), changes)?)
    }))
}

fn delete_to_line_edge(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    delete_by(state, |range| {
        let at = range.head();
        let text = state.text();
        let line = text.line_at(at).ok_or(EditError::InvalidSelection)?;
        Ok(match direction {
            Assoc::Before if at == line.range.start => at.saturating_sub(1),
            Assoc::Before => line.range.start,
            Assoc::After if at == line.range.end => (at + 1).min(text.len()),
            Assoc::After => line.range.end,
        })
    })
}

fn delete_group(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    delete_by(state, |range| {
        let text = state.text();
        let head = range.head();
        let line = text.line_at(head).ok_or(EditError::InvalidSelection)?;
        let start = line.range.start;
        let forward = direction == Assoc::After;
        let edge = if forward { line.range.end } else { start };
        if head == edge {
            return Ok(if forward {
                (head + 1).min(text.len())
            } else {
                head.saturating_sub(1)
            });
        }
        let units = line.text.to_units();
        let categorize = state.char_categorizer(head);
        let mut category: Option<CharCategory> = None;
        let mut at = head - start;
        while start + at != edge {
            let next = find_cluster_break(&units, at, direction, true)
                .ok_or(EditError::InvalidSelection)?;
            let cluster = &units[at.min(next)..at.max(next)];
            let current = categorize.category(cluster);
            if category.is_some_and(|category| current != category) {
                break;
            }
            if cluster != [u16::from(b' ')] || start + at != head {
                category = Some(current);
            }
            at = next;
        }
        Ok(start + at)
    })
}

fn delete_character(
    state: &EditorState,
    direction: Assoc,
    indent: Option<Indentation>,
) -> Result<Option<TransactionPlan>, EditError> {
    delete_by(state, |range| {
        deletion_target(state.text(), range.head(), direction, indent)
    })
}

pub(super) fn delete_by(
    state: &EditorState,
    mut target: impl FnMut(SelectionRange) -> Result<usize, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let text = state.text();
    let atoms = state.facet(&ATOMIC_RANGES)?;
    if atoms.iter().any(|set| set.end() > text.len()) {
        return Err(EditError::InvalidRange);
    }
    let skip_atomic = |mut pos, direction| {
        // Each set queries only the endpoint it received. A later set may
        // expand that endpoint, but does not restart the scan.
        for set in atoms.iter() {
            set.between(pos, pos, |range| {
                if range.from < pos && pos < range.to {
                    pos = if direction == Assoc::Before {
                        range.from
                    } else {
                        range.to
                    };
                }
                true
            });
        }
        pos
    };
    let mut event = "delete.selection";
    let edit = state.change_by_range(|range| {
        let (from, to) = if range.is_empty() {
            let at = range.head();
            let target = target(range)?;
            if target < at {
                event = "delete.backward";
                (skip_atomic(target, Assoc::Before), at)
            } else if target > at {
                event = "delete.forward";
                (at, skip_atomic(target, Assoc::After))
            } else {
                (at, at)
            }
        } else {
            (
                skip_atomic(range.from(), Assoc::Before),
                skip_atomic(range.to(), Assoc::After),
            )
        };
        if from == to {
            return Ok(RangeEdit {
                changes: ChangeSet::of(text.len(), [])?,
                selection: range,
                effects: Vec::new(),
            });
        }
        let assoc = if from < range.head() {
            Assoc::Before
        } else {
            Assoc::After
        };
        Ok(RangeEdit {
            changes: ChangeSet::of(text.len(), [Change::new(from..to, Text::default())])?,
            selection: EditorSelection::cursor(from, Some(assoc), None, None),
            effects: Vec::new(),
        })
    })?;
    Ok((!edit.changes.is_empty()).then(|| {
        let mut plan = edit.into_plan();
        plan.scroll_into_view = true;
        plan.annotations
            .push(Transaction::user_event_annotation().of(event.into()));
        if event == "delete.selection" {
            let key: Vec<_> = "Selection deleted".encode_utf16().collect();
            plan.effects.push(ANNOUNCE.of(state.phrase(&key, &[])));
        }
        plan
    }))
}

fn deletion_target(
    text: &Text,
    at: usize,
    direction: Assoc,
    indent: Option<Indentation>,
) -> Result<usize, EditError> {
    let line = text.line_at(at).ok_or(EditError::InvalidSelection)?;
    let start = line.range.start;
    match direction {
        Assoc::Before if at == start => return Ok(at.saturating_sub(1)),
        Assoc::After if at == line.range.end => return Ok((at + 1).min(text.len())),
        _ => {}
    }

    let local = at - start;
    let units = line.text.to_units();
    if let Some(indent) = indent
        && local < 200
        && let Some(drop) = indent_drop(&units[..local], indent)
    {
        return Ok(at - drop);
    }

    let forward = direction == Assoc::After;
    let cluster = |pos| {
        find_cluster_break(&units, pos, direction, forward).ok_or(EditError::InvalidSelection)
    };
    let mut target = cluster(local)?;
    if !forward
        && units[target..local]
            .iter()
            .any(|&u| matches!(u, 0xfe00..=0xfe0f))
    {
        target = cluster(target)?;
    }
    Ok(start + target)
}

fn indent_drop(prefix: &[u16], indent: Indentation) -> Option<usize> {
    const SPACE: u16 = b' ' as u16;
    const TAB: u16 = b'\t' as u16;
    if !prefix.iter().all(|&unit| matches!(unit, SPACE | TAB)) {
        return None;
    }
    if prefix.last() == Some(&TAB) {
        return Some(1);
    }
    let column = count_column(prefix, indent.tab_size, prefix.len());
    let width = indent.width();
    let remainder = column % width;
    let drop = if remainder == 0 { width } else { remainder };
    Some(
        prefix
            .iter()
            .rev()
            .take(drop)
            .take_while(|&&u| u == SPACE)
            .count(),
    )
}
