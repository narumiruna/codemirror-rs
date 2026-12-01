use std::ops::Range;

use crate::{
    Change, ChangeSet, EditError, EditorSelection, EditorState, LINE_SEPARATOR, RangeEdit,
    SelectionRange, Transaction,
    line_projection::{editor_lines, keeps_separate_breaks},
};

use super::offsets::{EditOffsets, LogicalOffsets, legal_range, replace_main_selection};

/// Plan the deletion that can precede the first edit of a composition session.
/// Call on the initial composition-start notification, or on the first
/// composition-update notification if the host did not get a start. Do not call
/// again during that session, or if the platform already prepares the selection.
/// The host owns session tracking and dispatch.
///
/// Pass a function that returns the start byte of the measured line block at
/// each endpoint of the primary range, in the current layout. Use whole line
/// blocks, not wrapped rows. A fold can join multiple logical lines into one
/// block. Return `None` when a block is unknown. If the primary range spans
/// distinct blocks, delete all nonempty ranges in one `input` transaction;
/// selection maps through the deletions and there is no reveal request.
///
/// A read-only state, primary caret, missing block, or single block produces
/// no transaction. Reject deletion ranges that split CRLF, and changes that
/// join separate CR and LF breaks. This does not run text input handlers.
/// Dispatch any proposal against this state before using [`plan_composition_input`].
pub fn plan_composition_start(
    state: &EditorState,
    mut line_block_start_at: impl FnMut(usize) -> Option<usize>,
) -> Result<Option<Transaction>, EditError> {
    let selection = state.selection();
    let main = selection.main().range();
    if state.read_only() || main.is_empty() {
        return Ok(None);
    }
    let source = state.text().as_str();
    if !legal_range(source, &main) {
        return Err(EditError::InvalidSelection);
    }
    let [Some(first), Some(last)] = [
        line_block_start_at(main.start),
        line_block_start_at(main.end),
    ] else {
        return Ok(None);
    };
    if first == last {
        return Ok(None);
    }
    let deletions = selection
        .ranges()
        .iter()
        .filter(|range| !range.is_empty())
        .map(|range| {
            let range = range.range();
            legal_range(source, &range)
                .then(|| Change::new(range, ""))
                .ok_or(EditError::InvalidSelection)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let changes = ChangeSet::new(deletions)?;
    if !keeps_separate_breaks(source, &changes) {
        return Err(EditError::InvalidRange);
    }
    Ok(Some(Transaction::new(changes).with_user_event("input")))
}

/// The part of the host composition session that produced an edit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompositionPhase {
    /// The first edit, not the start notification itself.
    Start,
    /// A subsequent edit, including a host-confirmed final edit.
    Continue,
}

/// A host-detected composition edit. All positions are UTF-8 bytes.
#[derive(Clone, Debug)]
pub struct CompositionInput<'a> {
    /// The old-document replacement range around the primary selection.
    pub range: Range<usize>,
    pub text: &'a str,
    /// The primary selection after this replacement alone, if known.
    pub selection: Option<SelectionRange>,
    /// The active composition node's range in the old document. Secondary
    /// edits touching this node are skipped. If absent, use the primary line.
    pub node: Option<Range<usize>>,
    pub phase: CompositionPhase,
}

/// Plan an accepted composition change without running ordinary input handlers.
/// Keep the proposed bytes and replicate eligible edits at other selections.
/// Replication uses default editor UTF-16 distances and matches logical line
/// endings. Custom separators use the primary replacement only. A secondary
/// edit that would split a scalar, split CRLF, or join separate breaks is skipped.
/// Invalid primary coordinates and a combined edit that joins separate breaks
/// return an error before dispatch. Read-only states return `None`.
///
/// The host detects composition and supplies its phase. Dispatch the result
/// against the same state to apply filtering, scrolling, and history. Use one
/// clock for transaction timestamps if the host records composition history.
pub fn plan_composition_input(
    state: &EditorState,
    input: CompositionInput<'_>,
) -> Result<Option<Transaction>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let text = state.text();
    let source = text.as_str();
    if !legal_range(source, &input.range)
        || input
            .node
            .as_ref()
            .is_some_and(|range| !legal_range(source, range))
    {
        return Err(EditError::InvalidRange);
    }
    let primary = ChangeSet::single(Change::new(input.range.clone(), input.text))?;
    if !keeps_separate_breaks(source, &primary) {
        return Err(EditError::InvalidRange);
    }
    let offsets = LogicalOffsets::new(source);
    let insert = LogicalOffsets::new(input.text);
    let primary_edit = EditOffsets::new(&offsets, &insert, input.range.clone());
    let primary_selection = input
        .selection
        .map(|range| {
            Ok::<_, EditError>((
                primary_edit
                    .editor_after(range.anchor())
                    .ok_or(EditError::InvalidSelection)?,
                primary_edit
                    .editor_after(range.head())
                    .ok_or(EditError::InvalidSelection)?,
            ))
        })
        .transpose()?;
    let selection = state.selection();
    let main = selection.main();
    let main_end = offsets.editor.editor(main.range().end);
    let end = primary_edit.units.end;
    let default_separator = state
        .context()
        .facet(&LINE_SEPARATOR)?
        .as_ref()
        .as_deref()
        .is_none_or(str::is_empty);
    let transaction = if default_separator
        && selection.ranges().len() > 1
        && legal_range(source, &main.range())
        && main_end.abs_diff(end) <= 10
    {
        let node = match input.node {
            Some(node) => node,
            None => {
                editor_lines(source)
                    .as_ref()
                    .unwrap_or(text)
                    .line_at(main.head())
                    .ok_or(EditError::InvalidSelection)?
                    .range
            }
        };
        let prior = &source[input.range];
        let removed_len = primary_edit.units.len();
        state.change_by_range(|range| {
            if range == main {
                return range_edit(range, primary.clone(), input.selection, source.len());
            }
            let previous = || range_edit(range, ChangeSet::default(), None, source.len());
            if !legal_range(source, &range.range()) {
                return previous();
            }
            let range_end = offsets.editor.editor(range.range().end);
            let Some(to) = shift(end, main_end, range_end) else {
                return previous();
            };
            let Some(from) = to
                .checked_sub(removed_len)
                .and_then(|at| offsets.source_at(at))
            else {
                return previous();
            };
            let Some(to) = offsets.source_at(to) else {
                return previous();
            };
            if (to >= node.start && from <= node.end)
                || !logical_chars(&source[from..to]).eq(logical_chars(prior))
            {
                return previous();
            }
            let changes = ChangeSet::single(Change::new(from..to, input.text))?;
            if !keeps_separate_breaks(source, &changes) {
                return previous();
            }
            let explicit = if let Some((anchor, head)) = primary_selection {
                let geometry = EditOffsets::new(&offsets, &insert, from..to);
                let map = |at| {
                    shift(at, main_end, range_end)
                        .or_else(|| (main_end > range_end).then_some(0))
                        .and_then(|at| geometry.source_after(at))
                };
                let (Some(anchor), Some(head)) = (map(anchor), map(head)) else {
                    return previous();
                };
                Some(EditorSelection::range(anchor, head, None, None, None))
            } else {
                None
            };
            range_edit(range, changes, explicit, source.len())
        })?
    } else {
        let mut transaction = Transaction::new(primary);
        if let Some(main) = input.selection {
            transaction = transaction.with_selection(replace_main_selection(
                selection,
                main,
                &offsets,
                &primary_edit,
                default_separator,
            )?);
        }
        transaction
    };
    if !keeps_separate_breaks(source, transaction.changes()) {
        return Err(EditError::InvalidRange);
    }
    Ok(Some(
        transaction
            .with_user_event(match input.phase {
                CompositionPhase::Start => "input.type.compose.start",
                CompositionPhase::Continue => "input.type.compose",
            })
            .with_scroll_into_view(),
    ))
}

fn range_edit(
    old: SelectionRange,
    changes: ChangeSet,
    selection: Option<SelectionRange>,
    len: usize,
) -> Result<RangeEdit, EditError> {
    let selection = match selection {
        Some(next) => next,
        None => old.map(&changes.desc(len)?)?,
    };
    Ok(RangeEdit {
        changes,
        selection,
        effects: Vec::new(),
    })
}

fn shift(position: usize, from: usize, to: usize) -> Option<usize> {
    if from <= to {
        position.checked_add(to - from)
    } else {
        position.checked_sub(from - to)
    }
}

fn logical_chars(source: &str) -> impl Iterator<Item = char> + '_ {
    let mut chars = source.chars().peekable();
    std::iter::from_fn(move || {
        let ch = chars.next()?;
        Some(if ch == '\r' {
            chars.next_if_eq(&'\n');
            '\n'
        } else {
            ch
        })
    })
}
