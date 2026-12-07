//! Merge lossless edits using State 6.7.6 transaction coordinate rules.

use std::ops::Range;

use crate::{
    Annotation, AnnotationType, Assoc, EditError, Transaction as ByteTransaction,
    change::utf16_changes::ChangePart,
};

use super::{
    ChangeDesc, ChangeSet, EditorSelection, EditorState, EffectMapping, PreparedTransaction,
    StateEffect, Text, Transaction, input::ChangeSpec, numeric,
};

pub(super) fn stamp(annotations: &mut Vec<Annotation>) {
    let key = ByteTransaction::time_annotation();
    if key.first_value(annotations).is_none() {
        let millis = std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_millis();
        annotations.push(key.of(u64::try_from(millis).unwrap_or(u64::MAX)));
    }
}

/// A change filter's decision about the proposed document changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChangePermission<N = usize> {
    /// Leave the changes eligible for acceptance by the other filters.
    Allow,
    /// Reject all document changes and skip the remaining filters.
    Reject,
    /// Reject edits inside these original-document UTF-16 unit ranges.
    /// Each list must be sorted and non-overlapping. See
    /// [`ChangeSet::filter_protected`] for valid ranges and endpoint rules.
    /// If two or more filters return `Protect`, their lists are joined,
    /// including touching ranges. An empty list counts in that join.
    Protect(Vec<Range<N>>),
}

/// Input to one unit-coordinate transaction spec.
#[derive(Clone, Copy, Debug)]
pub enum TransactionChanges<'a> {
    /// Parse raw insertions with the starting state's input configuration.
    Specs(&'a [ChangeSpec<'a>]),
    /// Use an existing change set without parsing its inserted text.
    Prepared(&'a ChangeSet),
    /// Process nested raw specifications and prepared sets in input order.
    /// All parts use the same original length, including after a prepared set.
    Group(&'a [TransactionChanges<'a>]),
}

/// One part of a headless transaction. The selection is in the document
/// after this part's edits, not in the combined result.
#[derive(Clone, Copy, Debug, Default)]
pub struct TransactionSpec<'a> {
    pub changes: Option<TransactionChanges<'a>>,
    pub selection: Option<&'a EditorSelection>,
    /// A proposal that has no checked representation. An explicit checked
    /// selection takes precedence, for example when a filter repairs it.
    pub pending_selection: Option<&'a PendingSelection>,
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

/// An explicit proposal that a checked editor cannot adopt. Filters can
/// inspect or replace it before application. Never substitute a valid caret.
#[derive(Clone, Debug)]
pub struct PendingSelection(std::sync::Arc<numeric::EditorSelection>);

impl From<numeric::EditorSelection> for PendingSelection {
    fn from(selection: numeric::EditorSelection) -> Self {
        Self(selection.into())
    }
}

impl PendingSelection {
    pub fn as_numeric(&self) -> &numeric::EditorSelection {
        &self.0
    }
}

/// Combined changes and an optional explicit selection in the result.
/// The host is responsible for scrolling. Apply to the starting state.
#[derive(Clone, Debug)]
pub struct TransactionPlan {
    pub changes: ChangeSet,
    pub selection: Option<EditorSelection>,
    /// Used only when `selection` is absent. See [`Self::set_numeric_selection`].
    pub pending_selection: Option<PendingSelection>,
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
            pending_selection: None,
            scroll_into_view: false,
            effects: Vec::new(),
            annotations: Vec::new(),
        }
    }

    /// Use a checked selection when possible. Otherwise keep the exact
    /// proposal for transaction hooks and refuse checked result evaluation.
    pub fn set_numeric_selection(&mut self, selection: numeric::EditorSelection) {
        self.selection = selection.to_checked().ok();
        self.pending_selection = self
            .selection
            .is_none()
            .then(|| PendingSelection(selection.into()));
    }

    /// The explicit proposal, including selections with no checked representation.
    pub fn explicit_selection(&self) -> Option<super::CandidateSelection<'_>> {
        self.selection
            .as_ref()
            .map(super::CandidateSelection::Checked)
            .or_else(|| {
                self.pending_selection
                    .as_ref()
                    .map(|s| super::CandidateSelection::Numeric(s.as_numeric()))
            })
    }

    /// Read the first annotation for this key.
    pub fn annotation<T: Send + Sync + 'static>(&self, key: &AnnotationType<T>) -> Option<&T> {
        key.first_value(&self.annotations)
    }

    /// Whether the plan's change description is nonempty.
    pub fn doc_changed(&self) -> bool {
        !self.changes.is_empty()
    }

    /// Match the first user event or one of its dot-separated subtypes.
    pub fn is_user_event(&self, event: &str) -> bool {
        crate::transaction_meta::matches_event_name(&self.annotations, event)
    }

    /// Read the first stock user event as exact UTF-16 units, including an explicit empty label.
    pub fn user_event_units(&self) -> Option<std::borrow::Cow<'_, [u16]>> {
        self.annotations
            .iter()
            .find_map(crate::Annotation::user_event_name_units)
    }

    /// Match an exact unit label or one of its dot-separated subtypes.
    pub fn is_user_event_units(&self, event: &[u16]) -> bool {
        self.user_event_units()
            .is_some_and(|label| crate::transaction_meta::event_matches_units(&label, event))
    }

    /// Borrow a prepared plan as a spec for normal hook resolution or for
    /// composition with other specs. This does not apply the plan.
    pub fn as_spec(&self) -> TransactionSpec<'_> {
        TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&self.changes)),
            selection: self.selection.as_ref(),
            pending_selection: self.pending_selection.as_ref(),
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
            None if self.pending_selection.is_some() => Err(EditError::InvalidSelection),
            None => start.selection().map(&self.changes, Assoc::Before),
        }
    }

    /// Apply this plan to its starting state, including any config replacement
    /// in its effects. Return the new snapshot, metadata, and text inverse
    /// without running transaction hooks again.
    pub fn apply(self, state: &EditorState) -> Result<Transaction, EditError> {
        self.prepare(state).apply()
    }

    /// Bind an already resolved plan to a source without running hooks.
    /// Result evaluation and validation are deferred until read or apply.
    pub fn prepare(self, state: &EditorState) -> PreparedTransaction<'_> {
        PreparedTransaction::new(state, self)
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

    fn map_selection(&mut self, desc: &ChangeDesc) -> Result<(), EditError> {
        if let Some(selection) = self.selection.take() {
            self.selection = Some(selection.map_desc(desc, Assoc::Before)?);
            self.pending_selection = None;
        } else if let Some(selection) = self.pending_selection.take() {
            self.set_numeric_selection(
                selection
                    .0
                    .map(&desc.into(), -1.)
                    .map_err(|_| EditError::InvalidSelection)?,
            );
        }
        Ok(())
    }

    fn filtered(mut self, changes: ChangeSet, back: &ChangeDesc) -> Result<Self, EditError> {
        self.map_selection(back)?;
        Ok(Self {
            changes,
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
        } else if let Some(selection) = &self.pending_selection {
            // State checks range.to against newDoc.length at construction.
            // A missing main is observed later, when a consumer requests it.
            if selection
                .0
                .ranges()
                .iter()
                .any(|r| r.is_none_or(|r| r.to > self.changes.new_length() as f64))
            {
                return Err(EditError::InvalidSelection);
            }
        }
        Ok(())
    }

    pub(super) fn stamp(&mut self) {
        stamp(&mut self.annotations);
    }

    pub(super) fn merge(mut self, next: Self, sequential: bool) -> Result<Self, EditError> {
        let (later, before_next) = if sequential {
            let identity = ChangeSet::of(next.changes.length(), [])?;
            (next.changes, identity)
        } else {
            let later = next.changes.map(&self.changes, false)?;
            // The pin's ChangeSet.mapDesc retains text and maps even over an identity.
            let before_next = self.changes.map_sections(next.changes.desc(), true)?;
            (later, before_next)
        };
        if next.selection.is_some() || next.pending_selection.is_some() {
            self.selection = next.selection;
            self.pending_selection = next.pending_selection;
            if !sequential {
                self.map_selection(before_next.desc())?;
            }
        } else {
            self.map_selection(later.desc())?;
        }
        self.effects = EffectMapping::Full(&later).map_effects(&self.effects);
        self.effects
            .extend(EffectMapping::Full(&before_next).map_effects(&next.effects));
        self.changes = self.changes.compose(&later)?;
        self.annotations.extend(next.annotations);
        self.scroll_into_view |= next.scroll_into_view;
        Ok(self)
    }
}

impl EditorState {
    /// Merge specs in order and resolve hooks to produce a read-only
    /// candidate tied to this state. The last explicit selection wins,
    /// mapped over other edits. Effects retain their order and use each
    /// spec's result coordinates. Prepared changes must match the input
    /// length of their spec. Any unfiltered spec bypasses all filters.
    ///
    /// Field and facet evaluation waits until a hook or caller reads the
    /// result, or until the caller applies the candidate. The final
    /// candidate retains any cached result from the hooks.
    pub fn prepare_transaction(
        &self,
        specs: &[TransactionSpec<'_>],
    ) -> Result<PreparedTransaction<'_>, EditError> {
        self.prepare_transaction_adjusting_annotations(specs, |_, _| {})
    }

    /// Prepare a transaction that binds caller-owned annotations to each
    /// checked candidate's changes before hooks can read its result.
    ///
    /// The adjustment runs after length and selection checks, including when
    /// a filter or extender creates a replacement candidate. It can change
    /// annotations only. It does not run again on a kept candidate or at
    /// application. Preserve annotations that belong to other producers.
    pub fn prepare_transaction_adjusting_annotations(
        &self,
        specs: &[TransactionSpec<'_>],
        adjust: impl Fn(&ChangeSet, &mut [Annotation]),
    ) -> Result<PreparedTransaction<'_>, EditError> {
        let plan = self.combine_specs(specs)?;
        self.resolve_hooks(plan, !specs.iter().any(|spec| spec.unfiltered), &adjust)
    }

    /// Resolve like [`Self::prepare_transaction`], but return a mutable
    /// draft. If an opt-in hook read the result, discard its cache. Applying
    /// the draft evaluates fields and facets again against the supplied
    /// starting state.
    pub fn resolve_transaction(
        &self,
        specs: &[TransactionSpec<'_>],
    ) -> Result<TransactionPlan, EditError> {
        self.prepare_transaction(specs)
            .map(PreparedTransaction::into_plan)
    }

    /// Resolve a mutable draft without calling change or transaction filters.
    /// Extenders still run. Discard any result cached by an opt-in extender.
    pub fn resolve_transaction_unfiltered(
        &self,
        specs: &[TransactionSpec<'_>],
    ) -> Result<TransactionPlan, EditError> {
        self.resolve_hooks(self.combine_specs(specs)?, false, &|_, _| {})
            .map(PreparedTransaction::into_plan)
    }

    /// Build standalone changes, including nested groups, without running hooks.
    /// Like EditorState.changes, a top-level prepared set passes through with
    /// its original length. A set inside a group must fit this document.
    pub fn changes_from_spec(&self, spec: TransactionChanges<'_>) -> Result<ChangeSet, EditError> {
        match spec {
            TransactionChanges::Prepared(set) => Ok(set.clone()),
            TransactionChanges::Specs(specs) => self.changes(specs),
            TransactionChanges::Group(parts) => self.changes_from_group(self.text().len(), parts),
        }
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
                Some(TransactionChanges::Group(parts)) => self.changes_from_group(length, parts)?,
            };
            let mut annotations = spec.annotations.to_vec();
            if let Some(event) = spec.user_event.filter(|event| !event.is_empty()) {
                annotations.push(ByteTransaction::user_event_annotation().of(event.to_owned()));
            }
            Ok(TransactionPlan {
                changes,
                selection: spec.selection.cloned(),
                pending_selection: spec
                    .pending_selection
                    .cloned()
                    .filter(|_| spec.selection.is_none()),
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

    fn changes_from_group(
        &self,
        length: usize,
        group: &[TransactionChanges<'_>],
    ) -> Result<ChangeSet, EditError> {
        let mut pending = vec![group.iter()];
        let mut raw: std::slice::Iter<'_, ChangeSpec<'_>> = [].iter();
        let parts = std::iter::from_fn(|| {
            loop {
                if let Some(spec) = raw.next() {
                    return Some(spec.parse(self.config()).map(ChangePart::Edit));
                }
                match pending.last_mut()?.next() {
                    Some(TransactionChanges::Specs(specs)) => raw = specs.iter(),
                    Some(TransactionChanges::Prepared(set)) => {
                        return Some(Ok(ChangePart::Prepared(set)));
                    }
                    Some(TransactionChanges::Group(parts)) => pending.push(parts.iter()),
                    None => {
                        pending.pop();
                    }
                }
            }
        });
        ChangeSet::from_parts(length, parts)
    }
}
