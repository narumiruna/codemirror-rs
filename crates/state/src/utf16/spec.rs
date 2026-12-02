//! Merge lossless edits using State 6.7.6 transaction coordinate rules.

use std::ops::Range;

use crate::{Annotation, AnnotationType, Assoc, EditError, Transaction as ByteTransaction};

use super::{
    ChangeDesc, ChangeSet, EditorSelection, EditorState, StateEffect, Text, Transaction,
    input::ChangeSpec,
};

/// A change filter's decision about the proposed document changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChangePermission {
    /// Leave the changes eligible for acceptance by the other filters.
    Allow,
    /// Reject all document changes and skip the remaining filters.
    Reject,
    /// Reject edits inside these original-document UTF-16 unit ranges.
    /// Each list must be sorted and non-overlapping. See
    /// [`ChangeSet::filter_protected`] for valid ranges and endpoint rules.
    /// If two or more filters return `Protect`, their lists are joined,
    /// including touching ranges. An empty list counts in that join.
    Protect(Vec<Range<usize>>),
}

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
    /// Map effects from the result of this part's edits into the merged result.
    pub effects: &'a [StateEffect],
    pub annotations: &'a [Annotation],
    pub user_event: Option<&'a str>,
    /// Skip change and transaction filters for the whole transaction.
    /// Transaction extenders still run.
    pub unfiltered: bool,
}

/// Combined changes and an optional explicit selection in the result.
/// The host is responsible for scrolling. Apply to the starting state.
#[derive(Clone, Debug)]
pub struct TransactionPlan {
    pub changes: ChangeSet,
    pub selection: Option<EditorSelection>,
    pub scroll_into_view: bool,
    pub effects: Vec<StateEffect>,
    pub annotations: Vec<Annotation>,
}

impl TransactionPlan {
    /// Begin with a prepared change set and no selection request or metadata.
    pub fn new(changes: ChangeSet) -> Self {
        Self {
            changes,
            selection: None,
            scroll_into_view: false,
            effects: Vec::new(),
            annotations: Vec::new(),
        }
    }

    /// Read the first annotation for this key.
    pub fn annotation<T: Send + Sync + 'static>(&self, key: &AnnotationType<T>) -> Option<&T> {
        self.annotations
            .iter()
            .find_map(|annotation| annotation.get(key))
    }

    /// Borrow a prepared plan as a spec for normal hook resolution or for
    /// composition with other specs. This does not apply the plan.
    pub fn as_spec(&self) -> TransactionSpec<'_> {
        TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&self.changes)),
            selection: self.selection.as_ref(),
            scroll_into_view: self.scroll_into_view,
            effects: &self.effects,
            annotations: &self.annotations,
            ..TransactionSpec::default()
        }
    }

    pub fn new_doc(&self, start: &EditorState) -> Result<Text, EditError> {
        self.changes.apply(start.text())
    }

    /// Read the proposed selection before the starting state's multiple-selection policy.
    pub fn new_selection(&self, start: &EditorState) -> Result<EditorSelection, EditError> {
        self.check(start)?;
        match &self.selection {
            Some(selection) => Ok(selection.clone()),
            None => start.selection().map(&self.changes, Assoc::Before),
        }
    }

    /// Apply this plan to its starting state, including any config replacement
    /// in its effects. Return the new snapshot, metadata, and text inverse
    /// without running transaction hooks again.
    pub fn apply(self, state: &EditorState) -> Result<Transaction, EditError> {
        state.apply_plan(self)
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
            effects: StateEffect::map_all(&self.effects, back),
            ..self
        })
    }

    pub(super) fn check(&self, start: &EditorState) -> Result<(), EditError> {
        if self.changes.length() != start.text().len() {
            return Err(EditError::MismatchedLength);
        }
        if let Some(selection) = &self.selection {
            selection.check(self.changes.new_length())?;
        }
        Ok(())
    }

    pub(super) fn stamp(&mut self) {
        let key = ByteTransaction::time_annotation();
        if self.annotation(key).is_none() {
            let millis = std::time::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_millis();
            self.annotations
                .push(key.of(u64::try_from(millis).unwrap_or(u64::MAX)));
        }
    }

    pub(super) fn merge(mut self, next: Self, sequential: bool) -> Result<Self, EditError> {
        let (later, before_next) = if sequential {
            let identity = ChangeSet::of(next.changes.length(), [])?;
            (next.changes, identity.desc().clone())
        } else {
            let later = next.changes.map(&self.changes, false)?;
            let before_next = self.changes.mapped_desc(next.changes.desc(), true)?;
            (later, before_next)
        };
        self.selection = match next.selection {
            Some(selection) if sequential => Some(selection),
            Some(selection) => Some(selection.map_desc(&before_next, Assoc::Before)?),
            None => self
                .selection
                .map(|selection| selection.map(&later, Assoc::Before))
                .transpose()?,
        };
        self.effects = StateEffect::map_all(&self.effects, later.desc());
        self.effects
            .extend(StateEffect::map_all(&next.effects, &before_next));
        self.changes = self.changes.compose(&later)?;
        self.annotations.extend(next.annotations);
        self.scroll_into_view |= next.scroll_into_view;
        Ok(self)
    }
}

impl EditorState {
    /// Merge specs in order, then resolve the configured hooks. The last
    /// explicit selection wins, mapped over other edits; effects retain
    /// their order and use each spec's result coordinates. Prepared changes
    /// must match the input length of their spec. The returned plan does not
    /// change this state or update fields. Any spec can bypass filters for
    /// the whole plan.
    pub fn resolve_transaction(
        &self,
        specs: &[TransactionSpec<'_>],
    ) -> Result<TransactionPlan, EditError> {
        let plan = self.combine_specs(specs)?;
        self.resolve_hooks(plan, !specs.iter().any(|spec| spec.unfiltered))
    }

    /// Merge specs and run extenders without calling change or transaction filters.
    pub fn resolve_transaction_unfiltered(
        &self,
        specs: &[TransactionSpec<'_>],
    ) -> Result<TransactionPlan, EditError> {
        self.resolve_hooks(self.combine_specs(specs)?, false)
    }

    fn combine_specs(&self, specs: &[TransactionSpec<'_>]) -> Result<TransactionPlan, EditError> {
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
            let mut annotations = spec.annotations.to_vec();
            if let Some(event) = spec.user_event.filter(|event| !event.is_empty()) {
                annotations.push(ByteTransaction::user_event_annotation().of(event.to_owned()));
            }
            Ok(TransactionPlan {
                changes,
                selection: spec.selection.cloned(),
                scroll_into_view: spec.scroll_into_view,
                effects: spec.effects.to_vec(),
                annotations,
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
            result = result.merge(resolve(spec, length)?, sequential)?;
        }
        Ok(result)
    }
}
