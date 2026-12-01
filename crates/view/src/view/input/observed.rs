use std::ops::Range;

use crate::{
    Change, ChangeSet, EditError, EditorSelection, EditorState, LINE_SEPARATOR, SelectionRange,
    Text, Transaction, line_projection::keeps_separate_breaks,
};

use super::super::cursor::skip_atomic_ranges;
use super::{
    InputChange, InputHandling,
    offsets::{
        EditOffsets, LogicalOffsets, legal_after_edit, legal_text_position, replace_main_selection,
    },
    process, replace_typed_selection, typed,
};

/// An ordinary text change already detected by the host. Unlike
/// [`super::InputProposal`], this lets the default planner choose the edit rule.
/// All positions are UTF-8 bytes in the current snapshot unless noted otherwise.
#[derive(Clone, Debug)]
pub struct ObservedInput<'a> {
    pub range: Range<usize>,
    /// Raw payload bytes, not parsed with the state's separator. LF and CRLF
    /// are raw endings; lone CR is content. This string cannot specify explicit
    /// line markers or an LF that is line content.
    pub text: &'a str,
    /// New primary selection after this exact edit alone, if known.
    pub selection: Option<SelectionRange>,
    /// Atomic ranges from the host's current layout. May overlap.
    pub atoms: &'a [Range<usize>],
}

/// Offer the exact text change to ordinary input handlers. The lazy default
/// can insert at a skipped atomic edge, or expand an edit covering at least a
/// third of the primary selection to all selections. The latter rule requires
/// no new primary selection, or a caret at the end of the inserted text. It
/// copies the primary selection's untouched prefix and suffix with their stored
/// line markers. Otherwise the default replaces only the reported range. If a
/// primary selection is supplied, retain the other ranges at their old logical
/// offsets. Raw documents with an explicit separator retain old byte offsets.
///
/// Read-only states return `None`. The default preserves bytes and rejects positions
/// inside UTF-8 scalars or raw CRLF endings, and splices that form a new raw CRLF.
/// The host detects input, validates handler proposals, and dispatches against the
/// same state.
/// Use [`super::plan_composition_input`] for input method composition.
pub fn plan_observed_input(
    state: &EditorState,
    input: ObservedInput<'_>,
) -> Result<Option<Transaction>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    if !legal_range(state.text(), &input.range) {
        return Err(EditError::InvalidRange);
    }
    let change = InputChange::new(state, input.range.clone(), input.text)?;
    match process(change, || default_edit(state, input), true)? {
        InputHandling::Handled(transaction) => Ok(transaction),
        InputHandling::Pass => unreachable!("the observed input planner supplies a default"),
    }
}

fn default_edit(state: &EditorState, input: ObservedInput<'_>) -> Result<Transaction, EditError> {
    let source = state.text();
    let old_selection = state.selection();
    let main = old_selection.main().range();
    let ObservedInput {
        range,
        text,
        selection,
        atoms,
    } = input;
    if old_selection
        .ranges()
        .iter()
        .any(|r| !legal_range(source, &r.range()))
        || atoms.iter().any(|atom| !legal_range(source, atom))
    {
        return Err(EditError::InvalidRange);
    }
    let insert = Text::new(text);
    let changes = ChangeSet::single(Change::from_text(range.clone(), insert.clone()))?;
    check_break_joins(source, &changes)?;
    if selection.is_some_and(|r| {
        !legal_after_edit(source, &range, &insert, r.anchor())
            || !legal_after_edit(source, &range, &insert, r.head())
    }) {
        return Err(EditError::InvalidSelection);
    }
    let inserted_end = range
        .start
        .checked_add(text.len())
        .ok_or(EditError::LengthOverflow)?;
    let before = range.start < main.start;
    if ((range.is_empty() && before) || range.start > main.end)
        && skip_atomic_ranges(atoms, if before { main.start } else { main.end }, before)
            == range.start
    {
        return Ok(typed(Transaction::new(changes).with_selection(
            EditorSelection::single(inserted_end, inserted_end),
        )));
    }
    if main.start <= range.start
        && range.end <= main.end
        && selection.is_none_or(|r| r.is_empty() && r.head() == inserted_end)
        && logical_len(source, range.clone()) >= logical_len(source, main.clone()).div_ceil(3)
    {
        let before = source
            .slice_owned(main.start..range.start)
            .expect("checked bounds");
        let after = source
            .slice_owned(range.end..main.end)
            .expect("checked bounds");
        let replacement = before.append_text(&insert)?.append_text(&after)?;
        let transaction = replace_typed_selection(state, &replacement)?;
        check_break_joins(source, transaction.changes())?;
        return Ok(transaction);
    }
    let mut transaction = Transaction::new(changes);
    if let Some(main) = selection {
        let selection = if old_selection.ranges().len() == 1 {
            EditorSelection::new(vec![main], 0)?
        } else {
            let stored = source.has_explicit_lines();
            let logical = stored
                || state
                    .context()
                    .facet(&LINE_SEPARATOR)?
                    .as_deref()
                    .is_none_or(str::is_empty);
            let snapshot = if stored {
                LogicalOffsets::for_text(source)
            } else {
                LogicalOffsets::new(source.as_str())
            };
            let inserted = LogicalOffsets::new(text);
            let edit = EditOffsets::new(&snapshot, &inserted, range);
            replace_main_selection(old_selection, main, &snapshot, &edit, logical)?
        };
        transaction = transaction.with_selection(selection);
    }
    Ok(typed(transaction))
}

fn legal_range(source: &Text, range: &Range<usize>) -> bool {
    range.start <= range.end
        && legal_text_position(source, range.start)
        && legal_text_position(source, range.end)
}

fn logical_len(source: &Text, range: Range<usize>) -> usize {
    let mut cursor = source
        .cursor_range(range.start, range.end)
        .expect("checked bounds");
    let mut units = 0;
    while let Some(part) = cursor.next() {
        units += if cursor.line_break() {
            1
        } else {
            part.encode_utf16().count()
        };
    }
    units
}

fn check_break_joins(source: &Text, changes: &ChangeSet) -> Result<(), EditError> {
    if !source.has_explicit_lines() {
        return keeps_separate_breaks(source.as_str(), changes)
            .then_some(())
            .ok_or(EditError::InvalidRange);
    }
    // A content CR and an explicit LF remain separate after a splice. Check
    // only the resulting splice boundaries for newly joined raw endings.
    let mut result = source.clone();
    changes.apply_to(&mut result)?;
    let (mut old, mut new) = (0, 0);
    for (range, insert) in changes.text_changes() {
        new += range.start - old;
        if result.splits_raw_crlf(new) || result.splits_raw_crlf(new + insert.len()) {
            return Err(EditError::InvalidRange);
        }
        old = range.end;
        new += insert.len();
    }
    Ok(())
}
