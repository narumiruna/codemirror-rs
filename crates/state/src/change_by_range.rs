//! Coordinate rules follow CodeMirror state 6.7.6, `EditorState.changeByRange`.

use crate::{
    Assoc, Change, ChangeSet, EditError, EditorSelection, EditorState, SelectionRange, StateEffect,
    Text, Transaction,
};

/// The result of editing one range in a multi-range selection.
#[derive(Debug)]
pub struct RangeEdit {
    /// Changes in the original document.
    pub changes: ChangeSet,
    /// The selection in the document after these changes alone.
    pub selection: SelectionRange,
    /// Positional effects use the same coordinates as the new selection.
    pub effects: Vec<StateEffect>,
}

impl EditorState {
    /// Replace every selected range with the given bytes, without parsing line endings.
    /// Put each caret after its replacement with [`Assoc::Before`], as CodeMirror
    /// does for a prebuilt `Text` replacement. If carets merge, the usual
    /// selection normalization rules apply. The transaction requires the current
    /// document's byte length.
    pub fn replace_selection(&self, text: &str) -> Result<Transaction, EditError> {
        self.replace_selection_with_text(Text::new(text))
    }

    fn replace_selection_with_text(&self, text: Text) -> Result<Transaction, EditError> {
        self.change_by_range(|selection| {
            let range = selection.range();
            let end = range
                .start
                .checked_add(text.len())
                .ok_or(EditError::InvalidRange)?;
            Ok(RangeEdit {
                changes: ChangeSet::single(Change::from_text(range, text.clone()))?,
                selection: EditorSelection::cursor(end, Some(Assoc::Before), None, None),
                effects: Vec::new(),
            })
        })
    }

    /// Parse the replacement using the state's line separator, then use
    /// [`Self::replace_selection`] to replace every selected range.
    pub fn replace_selection_parsed(&self, text: &str) -> Result<Transaction, EditError> {
        self.replace_selection_with_text(self.to_text(text))
    }

    /// Combine edits computed independently for each range in the current selection.
    /// Each callback sees the original document. Later ranges and effects
    /// map through the rebased earlier changes, which can join adjacent
    /// deletion sections even when the later edit is empty. The result is
    /// not applied yet. Its changes require the current document's byte
    /// length, even if there are no edits.
    pub fn change_by_range(
        &self,
        mut edit: impl FnMut(SelectionRange) -> Result<RangeEdit, EditError>,
    ) -> Result<Transaction, EditError> {
        let source = self.text();
        let validate = |edit: &RangeEdit| {
            edit.changes.check(source)?;
            if !edit
                .changes
                .is_boundary_after(source, edit.selection.anchor())
                || !edit
                    .changes
                    .is_boundary_after(source, edit.selection.head())
            {
                return Err(EditError::InvalidSelection);
            }
            Ok(())
        };

        let mut original = self.selection().ranges().iter().copied();
        let first = edit(original.next().expect("an editor selection is nonempty"))?;
        validate(&first)?;
        let mut changes = first.changes;
        let mut effects = first.effects;
        let mut ranges = vec![first.selection];
        for selection in original {
            let next = edit(selection)?;
            validate(&next)?;
            let accumulated = changes.desc(source.len())?;
            let next_desc = next.changes.desc(source.len())?;

            let mapped = next.changes.map(&accumulated, false)?;
            let after_accumulated = mapped.desc(accumulated.new_length())?;
            let after_next = accumulated.map_as_set(&next_desc, true)?;
            for range in &mut ranges {
                *range = range.map(&after_accumulated)?;
            }
            ranges.push(next.selection.map(&after_next)?);

            effects = StateEffect::map_all(&effects, &after_accumulated);
            effects.extend(StateEffect::map_all(&next.effects, &after_next));
            changes = changes.compose(&mapped, source.len())?;
        }

        let selection = EditorSelection::new(ranges, self.selection().main_index())?;
        Ok(Transaction::new(changes.bind_length(source.len()))
            .with_selection(selection)
            .with_effects(effects))
    }
}
