//! Per-range edit composition follows CodeMirror State 6.7.6 `changeByRange`.

use crate::{Assoc, EditError};

use super::{Change, ChangeSet, EditorSelection, EditorState, SelectionRange, TextInput};

/// An edit for one selected range. The changes use the original document's
/// units. The selection uses the document produced by only these changes.
#[derive(Debug)]
pub struct RangeEdit {
    pub changes: ChangeSet,
    pub selection: SelectionRange,
}

/// A plan to apply with [`EditorState::update`]. The selection uses the
/// coordinates after all of the plan's changes.
#[derive(Debug)]
pub struct SelectionEdit {
    pub changes: ChangeSet,
    pub selection: EditorSelection,
}

impl EditorState {
    /// Replace every selected range. Parse unit strings with the current
    /// separator; keep stored breaks intact in prebuilt text. Put a new
    /// `Assoc::Before` caret after each insertion, then map over the other
    /// replacements and normalize the selection.
    pub fn replace_selection(&self, insert: TextInput<'_>) -> Result<SelectionEdit, EditError> {
        let insert = insert.parse(self.config())?;
        self.change_by_range(|range| {
            let caret = range
                .from()
                .checked_add(insert.len())
                .ok_or(EditError::LengthOverflow)?;
            Ok(RangeEdit {
                changes: ChangeSet::of(
                    self.text().len(),
                    [Change::new(range.from()..range.to(), insert.clone())],
                )?,
                selection: EditorSelection::cursor(caret, Some(Assoc::Before), None, None),
            })
        })
    }

    /// Combine edits planned independently for each range in the current
    /// selection. Call the function in selection order. Rebase later changes
    /// over earlier changes and map each resulting selection accordingly.
    /// Each callback must return a change set bound to the original length.
    /// This does not modify the state or run extension effects.
    pub fn change_by_range(
        &self,
        mut edit: impl FnMut(SelectionRange) -> Result<RangeEdit, EditError>,
    ) -> Result<SelectionEdit, EditError> {
        let length = self.text().len();
        let mut prepare = |range| {
            let edit = edit(range)?;
            if edit.changes.length() != length {
                return Err(EditError::MismatchedLength);
            }
            if edit.selection.from().max(edit.selection.to()) > edit.changes.new_length() {
                return Err(EditError::InvalidSelection);
            }
            Ok(edit)
        };
        let selection = self.selection();
        let mut ranges = selection.ranges().iter().copied();
        let first = prepare(ranges.next().expect("selection is nonempty"))?;
        let mut changes = first.changes;
        let mut updated = vec![first.selection];
        for range in ranges {
            let next = prepare(range)?;
            let mapped = next.changes.map(&changes, false)?;
            for range in &mut updated {
                *range = range.map(mapped.desc(), Assoc::Before)?;
            }
            let before_next = changes.mapped_desc(next.changes.desc(), true)?;
            updated.push(next.selection.map(&before_next, Assoc::Before)?);
            changes = changes.compose(&mapped)?;
        }
        Ok(SelectionEdit {
            changes,
            selection: EditorSelection::new(updated, selection.main_index())?,
        })
    }
}
