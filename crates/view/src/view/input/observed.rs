use std::ops::Range;

use crate::{
    Change, ChangeSet, EditError, EditorSelection, EditorState, LINE_SEPARATOR, SelectionRange,
    Transaction, line_projection::keeps_separate_breaks,
};

use super::super::cursor::skip_atomic_ranges;
use super::{
    InputChange, InputHandling,
    offsets::{EditOffsets, LogicalOffsets, legal_after_edit, legal_range, replace_main_selection},
    process, replace_typed_selection, typed,
};

/// An ordinary text change already detected by the host. Unlike
/// [`super::InputProposal`], this lets the default planner choose the edit rule.
/// All positions are UTF-8 bytes in the current snapshot unless noted otherwise.
#[derive(Clone, Debug)]
pub struct ObservedInput<'a> {
    pub range: Range<usize>,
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
/// copies the primary selection's untouched prefix and suffix with the input.
/// Otherwise the default replaces only the reported range. If a primary
/// selection is supplied, retain the other ranges at their old logical offsets
/// with the default line policy, or their old byte offsets with an explicit one.
///
/// Read-only states return `None`. The default preserves bytes and rejects split
/// scalar/CRLF positions and newly joined line breaks. The host still detects
/// input, validates handler proposals, and dispatches against the same state.
/// Use [`super::plan_composition_input`] for input method composition.
pub fn plan_observed_input(
    state: &EditorState,
    input: ObservedInput<'_>,
) -> Result<Option<Transaction>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let source = state.text().as_str();
    if !legal_range(source, &input.range) {
        return Err(EditError::InvalidRange);
    }
    let change = InputChange::new(state, input.range.clone(), input.text)?;
    match process(change, || default_edit(state, source, input), true)? {
        InputHandling::Handled(transaction) => Ok(transaction),
        InputHandling::Pass => unreachable!("the observed input planner supplies a default"),
    }
}

fn default_edit(
    state: &EditorState,
    source: &str,
    input: ObservedInput<'_>,
) -> Result<Transaction, EditError> {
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
    let changes = ChangeSet::single(Change::new(range.clone(), text))?;
    if !keeps_separate_breaks(source, &changes) {
        return Err(EditError::InvalidRange);
    }
    if selection.is_some_and(|r| {
        !legal_after_edit(source, &range, text, r.anchor())
            || !legal_after_edit(source, &range, text, r.head())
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
        && logical_len(&source[range.clone()]) >= logical_len(&source[main.clone()]).div_ceil(3)
    {
        let replacement = [
            &source[main.start..range.start],
            text,
            &source[range.end..main.end],
        ]
        .concat();
        let transaction = replace_typed_selection(state, &replacement)?;
        if !keeps_separate_breaks(source, transaction.changes()) {
            return Err(EditError::InvalidRange);
        }
        return Ok(transaction);
    }
    let mut transaction = Transaction::new(changes);
    if let Some(main) = selection {
        let selection = if old_selection.ranges().len() == 1 {
            EditorSelection::new(vec![main], 0)?
        } else {
            let default = state
                .context()
                .facet(&LINE_SEPARATOR)?
                .as_deref()
                .is_none_or(str::is_empty);
            let snapshot = LogicalOffsets::new(source);
            let inserted = LogicalOffsets::new(text);
            let edit = EditOffsets::new(&snapshot, &inserted, range);
            replace_main_selection(old_selection, main, &snapshot, &edit, default)?
        };
        transaction = transaction.with_selection(selection);
    }
    Ok(typed(transaction))
}

fn logical_len(text: &str) -> usize {
    text.encode_utf16().count() - text.matches("\r\n").count()
}
