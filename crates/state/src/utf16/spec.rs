//! Merge lossless edits using State 6.7.6 transaction coordinate rules.

use std::ops::Range;

use crate::{Assoc, EditError};

use super::{ChangeDesc, ChangeSet, EditorSelection, EditorState, Transaction, input::ChangeSpec};

/// Input to one unit-coordinate transaction spec.
#[derive(Clone, Copy, Debug)]
pub enum TransactionChanges<'a> {
    /// Parse raw insertions with the starting state's input configuration.
    Specs(&'a [ChangeSpec<'a>]),
    /// Use an existing change set without parsing its inserted text.
    Prepared(&'a ChangeSet),
}

/// One part of a headless transaction. The selection is in the document
/// after this part's edits, not in the combined result.
#[derive(Clone, Copy, Debug, Default)]
pub struct TransactionSpec<'a> {
    pub changes: Option<TransactionChanges<'a>>,
    pub selection: Option<&'a EditorSelection>,
    /// Use the preceding parts' edited document as this part's input.
    /// Otherwise, use the starting document.
    pub sequential: bool,
    /// Ask the host to reveal the final selection.
    pub scroll_into_view: bool,
}

/// Combined changes and an optional explicit selection in the result.
/// The host is responsible for scrolling. Apply to the starting state.
#[derive(Debug)]
pub struct TransactionPlan {
    pub changes: ChangeSet,
    pub selection: Option<EditorSelection>,
    pub scroll_into_view: bool,
}

impl TransactionPlan {
    /// Apply this plan to its starting state and return the new snapshot
    /// with the inverse edit. This consumes the explicit selection.
    pub fn apply(self, state: &EditorState) -> Result<Transaction, EditError> {
        state.update(&self.changes, self.selection)
    }

    /// Deny edits within protected original-document unit ranges. Keep the
    /// scroll request and map the explicit selection back over denied edits.
    /// The ranges must be sorted and non-overlapping. See
    /// [`ChangeSet::filter_protected`] for endpoint rules.
    pub fn filter_protected(self, protected: &[Range<usize>]) -> Result<Self, EditError> {
        let (allowed, denied) = self.changes.filter_protected(protected)?;
        let back = denied.map(allowed.desc(), false)?.inverted();
        self.filtered(allowed, &back)
    }

    /// Deny all document changes. Keep the scroll request and map the
    /// explicit selection back to the unedited document.
    pub fn reject_changes(self) -> Result<Self, EditError> {
        let allowed = ChangeSet::of(self.changes.length(), [])?;
        let back = self.changes.desc().inverted();
        self.filtered(allowed, &back)
    }

    fn filtered(self, changes: ChangeSet, back: &ChangeDesc) -> Result<Self, EditError> {
        let selection = self
            .selection
            .map(|selection| selection.map_desc(back, Assoc::Before))
            .transpose()?;
        Ok(Self {
            changes,
            selection,
            ..self
        })
    }
}

impl EditorState {
    /// Merge specs into one plan without updating this state. The last
    /// explicit selection wins, mapped over the other accepted edits. If
    /// none is supplied, applying the plan maps the original selection.
    /// Prepared changes must match the input length of their spec.
    /// Effects and extension-based filters are not run by the unit path.
    pub fn resolve_transaction(
        &self,
        specs: &[TransactionSpec<'_>],
    ) -> Result<TransactionPlan, EditError> {
        let original = self.text().len();
        let resolve = |spec: TransactionSpec<'_>, length| {
            let changes = match spec.changes {
                None => ChangeSet::of(length, [])?,
                Some(TransactionChanges::Specs(input)) => self.changes_for_len(length, input)?,
                Some(TransactionChanges::Prepared(changes)) if changes.length() == length => {
                    changes.clone()
                }
                Some(TransactionChanges::Prepared(_)) => return Err(EditError::MismatchedLength),
            };
            Ok(TransactionPlan {
                changes,
                selection: spec.selection.cloned(),
                scroll_into_view: spec.scroll_into_view,
            })
        };
        let mut specs = specs.iter().copied();
        let mut result = resolve(specs.next().unwrap_or_default(), original)?;
        for spec in specs {
            let sequential = spec.sequential;
            let length = if sequential {
                result.changes.new_length()
            } else {
                original
            };
            let next = resolve(spec, length)?;
            if sequential {
                result.selection = match (next.selection, result.selection) {
                    (Some(selection), _) => Some(selection),
                    (None, previous) => map_selection(previous, &next.changes)?,
                };
                result.changes = result.changes.compose(&next.changes)?;
            } else {
                let mapped = next.changes.map(&result.changes, false)?;
                result.selection = if let Some(selection) = next.selection {
                    let before = result.changes.mapped_desc(next.changes.desc(), true)?;
                    Some(selection.map_desc(&before, Assoc::Before)?)
                } else {
                    map_selection(result.selection, &mapped)?
                };
                result.changes = result.changes.compose(&mapped)?;
            }
            result.scroll_into_view |= next.scroll_into_view;
        }
        Ok(result)
    }
}

fn map_selection(
    selection: Option<EditorSelection>,
    changes: &ChangeSet,
) -> Result<Option<EditorSelection>, EditError> {
    selection
        .map(|selection| selection.map(changes, Assoc::Before))
        .transpose()
}
