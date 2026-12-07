//! Transaction dispatch and history replay in lossless coordinates.

use std::fmt;

use codemirror_state::{
    Annotation, AnnotationType, EditError, Transaction as ByteTransaction,
    utf16::{
        ChangeSet, EditorState, PreparedTransaction, StateEffect, Transaction, TransactionChanges,
        TransactionPlan, TransactionSpec,
    },
};

use super::{
    HISTORY_CONFIG, History, UpdateMetadata,
    installed::require_driver_state,
    journal::{AcceptedEdit, ReplayRequest},
};

impl<'a> UpdateMetadata<'a> {
    pub(super) fn from_plan(plan: &'a TransactionPlan) -> Self {
        Self {
            time: plan.annotation(ByteTransaction::time_annotation()).copied(),
            user_event: plan
                .annotation(ByteTransaction::user_event_annotation())
                .map(String::as_str),
            isolation: plan
                .annotation(ByteTransaction::history_isolation_annotation())
                .copied(),
        }
    }
}

impl<'a> ReplayRequest<'a> {
    pub(super) fn spec(&self, redo: bool, annotations: &'a [Annotation]) -> TransactionSpec<'a> {
        match self {
            Self::Selection(selection) => TransactionSpec {
                selection: selection.checked(),
                pending_selection: selection.pending(),
                annotations,
                user_event: Some(if redo { "select.redo" } else { "select.undo" }),
                scroll_into_view: true,
                ..TransactionSpec::default()
            },
            Self::Edit(edit) => TransactionSpec {
                changes: edit.changes.as_ref().map(TransactionChanges::Prepared),
                selection: edit.selection.as_ref().and_then(|s| s.checked()),
                pending_selection: edit.selection.as_ref().and_then(|s| s.pending()),
                effects: &edit.effects,
                annotations,
                user_event: Some(if redo { "redo" } else { "undo" }),
                scroll_into_view: true,
                unfiltered: true,
                ..TransactionSpec::default()
            },
        }
    }
}

pub(super) fn apply_driver_candidate(
    prepared: PreparedTransaction<'_>,
) -> Result<Transaction, EditError> {
    require_driver_state(prepared.state()?)?;
    prepared.apply()
}

type Invert =
    dyn Fn(&EditorState, &TransactionPlan, &Transaction) -> Vec<StateEffect> + Send + Sync;

#[derive(Default)]
pub(super) struct Inverters(Vec<Box<Invert>>);

impl fmt::Debug for Inverters {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Inverters")
            .field(&self.0.len())
            .finish()
    }
}

impl Inverters {
    pub(super) fn run(
        &self,
        start: &EditorState,
        plan: &TransactionPlan,
        applied: &Transaction,
    ) -> Vec<StateEffect> {
        self.0
            .iter()
            .flat_map(|invert| invert(start, plan, applied))
            .collect()
    }
}

/// An accepted history update. The changes use the starting document's units.
/// The transaction includes the inverse edit, new snapshot, effects, and
/// annotations. Hosts can use the effects and scroll request after dispatch.
#[derive(Debug)]
pub struct HistoryUpdate {
    pub changes: ChangeSet,
    pub transaction: Transaction,
}

impl History {
    /// Register an effect inverter. The callback receives the starting state,
    /// accepted plan (after transaction hooks), and applied result. Return
    /// effects to replay with the inverse. The inverters run in registration
    /// order, including on replay, but not for updates excluded from history.
    /// History JSON does not store the callbacks or effects.
    pub fn add_inverter(
        &mut self,
        invert: impl Fn(&EditorState, &TransactionPlan, &Transaction) -> Vec<StateEffect>
        + Send
        + Sync
        + 'static,
    ) {
        self.inverters.0.push(Box::new(invert));
    }

    /// Resolve and apply lossless transaction specs. Record accepted edits and
    /// explicit selection updates using the plan's time, user event, history
    /// isolation, and add-to-history annotations. An error leaves the history
    /// and state unchanged. Use [`Self::update`] to apply accepted changes
    /// without running the state's transaction hooks.
    pub fn dispatch(&mut self, specs: &[TransactionSpec<'_>]) -> Result<HistoryUpdate, EditError> {
        require_driver_state(&self.state)?;
        let prepared = self.state.prepare_transaction(specs)?;
        let plan = prepared.plan().clone();
        let tr = apply_driver_candidate(prepared)?;
        self.record_resolved(plan, tr)
    }

    /// Apply a prepared transaction and retain any result read by its hooks.
    /// Prepare it from a clone of this history's current snapshot. Reject a
    /// different starting snapshot without evaluating or recording the edit.
    pub fn apply_prepared(
        &mut self,
        prepared: PreparedTransaction<'_>,
    ) -> Result<HistoryUpdate, EditError> {
        if !self.state.same_snapshot(prepared.start()) {
            return Err(EditError::MismatchedSnapshot);
        }
        require_driver_state(&self.state)?;
        let plan = prepared.plan().clone();
        let tr = apply_driver_candidate(prepared)?;
        self.record_resolved(plan, tr)
    }

    /// Apply an already resolved plan to this history's current snapshot.
    /// Use [`Self::apply_prepared`] to reuse a result that a hook evaluated.
    /// This records accepted changes or maps history for unrecorded edits
    /// without calling the state's transaction hooks again.
    pub fn apply_resolved(&mut self, plan: TransactionPlan) -> Result<HistoryUpdate, EditError> {
        require_driver_state(&self.state)?;
        let tr = apply_driver_candidate(plan.clone().prepare(&self.state))?;
        self.record_resolved(plan, tr)
    }

    fn record_resolved(
        &mut self,
        plan: TransactionPlan,
        tr: Transaction,
    ) -> Result<HistoryUpdate, EditError> {
        let keep = plan.annotation(ByteTransaction::add_to_history_annotation()) != Some(&false);
        self.record(&plan, &tr, keep, UpdateMetadata::from_plan(&plan))?;
        Ok(HistoryUpdate {
            changes: plan.changes,
            transaction: tr,
        })
    }

    /// Undo one edit group and expose its accepted transaction. Edit replay
    /// bypasses filters, but extenders still run. See [`Self::undo`].
    pub fn undo_transaction(&mut self) -> Result<Option<HistoryUpdate>, EditError> {
        self.replay(false, false)
    }

    /// Redo one edit group and expose its accepted transaction.
    pub fn redo_transaction(&mut self) -> Result<Option<HistoryUpdate>, EditError> {
        self.replay(true, false)
    }

    /// Undo the newest selection step if present, or fall back to edit undo.
    /// Selection replay runs the starting state's filters and extenders.
    pub fn undo_selection_transaction(&mut self) -> Result<Option<HistoryUpdate>, EditError> {
        self.replay(false, true)
    }

    /// Redo the newest selection step if present, or fall back to edit redo.
    pub fn redo_selection_transaction(&mut self) -> Result<Option<HistoryUpdate>, EditError> {
        self.replay(true, true)
    }

    fn replay(
        &mut self,
        redo: bool,
        only_selection: bool,
    ) -> Result<Option<HistoryUpdate>, EditError> {
        require_driver_state(&self.state)?;
        if !only_selection && self.state.read_only() {
            return Ok(None);
        }
        let marker = AnnotationType::new();
        let annotation = [marker.of(())];
        let Some(replay) =
            self.journal
                .prepare_replay(redo, only_selection, &self.state.selection().into())?
        else {
            return Ok(None);
        };
        let prepared = self
            .state
            .prepare_transaction(&[replay.request().spec(redo, &annotation)])?;
        let plan = prepared.plan().clone();
        let tr = apply_driver_candidate(prepared)?;
        if plan.annotation(&marker).is_none() {
            // A filter that discards the replay marker proposed an ordinary
            // transaction. Do not pop the original selection step.
            return self.record_resolved(plan, tr).map(Some);
        }
        let configured = tr.state.facet(&HISTORY_CONFIG)?;
        let policy = configured.as_ref().as_ref().unwrap_or(&self.local_policy);
        let inverse_effects = self.inverters.run(&self.state, &plan, &tr);
        replay.commit(
            AcceptedEdit {
                changes: &plan.changes,
                inverse: &tr.inverse,
                start_selection: &self.state.selection().into(),
                inverse_effects,
            },
            policy.min_depth,
        );
        self.state.clone_from(&tr.state);
        Ok(Some(HistoryUpdate {
            changes: plan.changes,
            transaction: tr,
        }))
    }
}
