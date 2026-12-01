use crate::{ChangeDesc, EditError, EditorState, StateEffect, Text, Transaction};

/// Coordinates used by the second transaction in a merge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransactionCoordinates {
    /// Both transactions describe changes in the original document.
    Original,
    /// The second transaction describes changes in the result of the first one.
    Sequential,
}

impl EditorState {
    /// Combine transaction specs and run the state's filters and extenders on
    /// the result. The first spec always starts in the current document. Each
    /// later spec uses its specified coordinates. Selections and effects in a
    /// spec refer to the result of that spec's own changes.
    ///
    /// Each spec's changes and explicit selection must be valid byte ranges in
    /// its own document, even if a later spec overrides them. This does not
    /// parse insertions again or modify the state. If there is no explicit
    /// time, stamp the merged transaction in Unix epoch milliseconds before
    /// running hooks. The changes built from specs require the start document's
    /// byte length, even if there are no specs or edits. This also applies when
    /// a filter returns replacement specs. If any spec disables filtering, only
    /// the extenders run. Pass the result to [`Self::apply_resolved`] on the
    /// unchanged start state to apply it without running the hooks again.
    /// The result retains accepted replacements even when the bytes match.
    /// They still map selections and appear as changes to state fields.
    pub fn resolve_transaction_specs(
        &self,
        specs: impl IntoIterator<Item = (TransactionCoordinates, Transaction)>,
    ) -> Result<Transaction, EditError> {
        let mut transaction = self.filter_transaction(self.combine_transaction_specs(specs)?)?;
        // Mark the final transaction: a filter can replace the entire draft.
        transaction.preserve_spec_replacements = true;
        Ok(transaction)
    }

    pub(crate) fn combine_transaction_specs(
        &self,
        specs: impl IntoIterator<Item = (TransactionCoordinates, Transaction)>,
    ) -> Result<Transaction, EditError> {
        let source = self.text();
        let mut specs = specs.into_iter();
        let mut combined = specs.next().map(|(_, spec)| spec).unwrap_or_default();
        combined.check_candidate(source)?;
        for (coordinates, next) in specs {
            match coordinates {
                TransactionCoordinates::Original => next.check_candidate(source)?,
                TransactionCoordinates::Sequential => {
                    let mut prefix = source.clone();
                    combined.changes.apply_to(&mut prefix)?;
                    next.check_candidate(&prefix)?;
                }
            }
            combined = combined.merge(next, source.len(), coordinates)?;
        }
        combined.check_candidate(source)?;
        combined.changes = combined.changes.bind_length(source.len());
        Ok(combined.with_default_time())
    }
}

impl Transaction {
    pub(crate) fn check_candidate(&self, source: &Text) -> Result<(), EditError> {
        self.changes.check(source)?;
        if let Some(selection) = &self.selection {
            selection.check(|pos| self.changes.is_boundary_after(source, pos))?;
        }
        Ok(())
    }

    /// Combine two transaction specifications without applying them.
    ///
    /// Explicit selections and effects start in the result of their own edit.
    /// In original coordinates, later effects map through the rebased earlier
    /// changes, which can join adjacent deletion sections even when the later
    /// edit is empty. In sequential coordinates, later effect mappers receive
    /// an empty description of their result. Unlike CodeMirror's input-length
    /// description, this lets them map positions in a newly inserted suffix.
    /// The later explicit selection and the first annotation of a given type win.
    /// If either transaction came from [`EditorState::resolve_transaction_specs`],
    /// the result retains accepted replacements even when the bytes match.
    pub fn merge(
        mut self,
        other: Self,
        original_length: usize,
        coordinates: TransactionCoordinates,
    ) -> Result<Self, EditError> {
        let first = self.changes.desc(original_length)?;
        let (later, after_first, after_second) = match coordinates {
            TransactionCoordinates::Original => {
                let second = other.changes.desc(original_length)?;
                let later = other.changes.map(&first, false)?;
                let after_first = later.desc(first.new_length())?;
                (later, after_first, Some(first.map_as_set(&second, true)?))
            }
            TransactionCoordinates::Sequential => {
                let after_first = other.changes.desc(first.new_length())?;
                (other.changes, after_first, None)
            }
        };
        self.selection = match (other.selection, after_second.as_ref()) {
            (Some(selection), Some(after)) => Some(selection.map_desc(after)?),
            (Some(selection), None) => Some(selection),
            (None, _) => self
                .selection
                .map(|selection| selection.map_desc(&after_first))
                .transpose()?,
        };
        self.effects = StateEffect::map_all(&self.effects, &after_first);
        if !other.effects.is_empty() {
            let mapping = match after_second {
                Some(after) => after,
                None => ChangeDesc::new(after_first.new_length(), Vec::new())?,
            };
            self.effects
                .extend(StateEffect::map_all(&other.effects, &mapping));
        }
        self.changes = self.changes.compose(&later, original_length)?;
        self.annotations.extend(other.annotations);
        self.scroll_into_view |= other.scroll_into_view;
        self.unfiltered |= other.unfiltered;
        self.preserve_spec_replacements |= other.preserve_spec_replacements;
        Ok(self)
    }
}
