use codemirror_state::{
    Assoc, EditError, Transaction,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, RangeEdit, TransactionPlan,
        find_cluster_break,
    },
};

/// Swap the pieces on either side of each caret, using the pinned cluster
/// breaks in its stored line. At a line edge, the adjacent stored break is one
/// piece. Split at the original caret offset, even inside a surrogate pair or
/// cluster. The swap does not reparse line separators or replace lone surrogates.
///
/// Skip nonempty selections and document edges. Rebase overlapping swaps in
/// selection order and move each eligible caret to the end of its replacement.
/// Even swaps of identical pieces produce an undoable replacement. Return
/// `None` in read-only state or when no caret is eligible. The plan requests
/// reveal with the `move.character` user event.
pub fn transpose_chars(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let text = state.text();
    let edit = state.change_by_range(|range| {
        let at = range.head();
        let (changes, selection) = if !range.is_empty() || at == 0 || at == text.len() {
            (ChangeSet::of(text.len(), [])?, range)
        } else {
            let line = text.line_at(at).ok_or(EditError::InvalidSelection)?;
            let start = line.range.start;
            let units = line.text.to_units();
            let cluster = |direction| {
                find_cluster_break(&units, at - start, direction, true)
                    .map(|offset| start + offset)
                    .ok_or(EditError::InvalidSelection)
            };
            let from = if at == start {
                at - 1
            } else {
                cluster(Assoc::Before)?
            };
            let to = if at == line.range.end {
                at + 1
            } else {
                cluster(Assoc::After)?
            };
            let insert = text.slice(at..to)?.append(&text.slice(from..at)?)?;
            (
                ChangeSet::of(text.len(), [Change::new(from..to, insert)])?,
                EditorSelection::cursor(to, None, None, None),
            )
        };
        Ok(RangeEdit {
            changes,
            selection,
            effects: Vec::new(),
        })
    })?;
    Ok((!edit.changes.is_empty()).then(|| TransactionPlan {
        scroll_into_view: true,
        annotations: vec![Transaction::user_event_annotation().of("move.character".into())],
        ..edit.into_plan()
    }))
}
