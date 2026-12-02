//! Transaction dispatch and history replay in lossless coordinates.

use std::fmt;

use codemirror_state::{
    AnnotationType, EditError, Transaction as ByteTransaction,
    utf16::{
        ChangeSet, EditorState, StateEffect, Transaction, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};

use super::{BranchMapping, Entry, History, UpdateMetadata};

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
        let plan = self.state.resolve_transaction(specs)?;
        self.apply_resolved(plan)
    }

    /// Apply an already resolved plan to this history's current snapshot.
    /// This records accepted changes or maps history for unrecorded edits
    /// without calling the state's transaction hooks again.
    pub fn apply_resolved(&mut self, plan: TransactionPlan) -> Result<HistoryUpdate, EditError> {
        let tr = plan.clone().apply(&self.state)?;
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
        if !only_selection && self.state.read_only() {
            return Ok(None);
        }
        let source = if redo { &self.redo } else { &self.undo };
        let selection_step = if only_selection {
            source.selections_after().last()
        } else {
            None
        };
        let selection_replay = selection_step.is_some();
        let marker = AnnotationType::new();
        let annotation = [marker.of(())];
        let (rest, reverse_selection, spec) = if let Some(selection) = selection_step {
            (
                None,
                source.selections_after()[0].clone(),
                TransactionSpec {
                    selection: Some(selection),
                    annotations: &annotation,
                    user_event: Some(if redo { "select.redo" } else { "select.undo" }),
                    scroll_into_view: true,
                    ..TransactionSpec::default()
                },
            )
        } else {
            let Some(entry) = source.entries.back() else {
                return Ok(None);
            };
            let rest = entry
                .older_mapping
                .as_ref()
                .map(|map| BranchMapping::prepare(source, 1, map.clone()))
                .transpose()?;
            (
                rest,
                entry.reverse_selection()?,
                TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&entry.changes)),
                    selection: Some(&entry.selection),
                    effects: &entry.effects,
                    annotations: &annotation,
                    user_event: Some(if redo { "redo" } else { "undo" }),
                    scroll_into_view: true,
                    unfiltered: true,
                    ..TransactionSpec::default()
                },
            )
        };
        let plan = self.state.resolve_transaction(&[spec])?;
        if plan.annotation(&marker).is_none() {
            // A filter that discards the replay marker proposed an ordinary
            // transaction. Do not pop the original selection step.
            return self.apply_resolved(plan).map(Some);
        }
        let tr = plan.clone().apply(&self.state)?;
        let inverse_effects = self.inverters.run(&self.state, &plan, &tr);
        let (source, target) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if selection_replay {
            source.selections_after_mut().pop();
        } else {
            source.entries.pop_back();
            if let Some(rest) = rest {
                rest.apply(source);
            }
        }
        if plan.changes.is_empty() && inverse_effects.is_empty() {
            target.add_selection(self.state.selection());
        } else {
            target.store(
                Entry::new(tr.inverse.clone(), reverse_selection, inverse_effects),
                false,
                self.config.min_depth,
            );
        }
        self.state.clone_from(&tr.state);
        self.grouping.reset();
        Ok(Some(HistoryUpdate {
            changes: plan.changes,
            transaction: tr,
        }))
    }
}
