//! Headless undo and redo in UTF-16 code units, including positions between
//! surrogate halves. Use [`History::update_with_metadata`] for optional timed
//! grouping. Set the branch depth, delay, and join predicate on [`History`],
//! or supply typed policy providers with [`history`] or [`HISTORY_CONFIG`].
//! When the accepted result state supplies at least one input to the facet,
//! its combined policy replaces all three local settings for that update or
//! replay. Changing policy alone does not clear or prune either branch.
//! Use [`History::dispatch`] to resolve transaction hooks before recording an
//! edit, and [`History::add_inverter`] to record effects. This path has no
//! explicit group API. For immutable, state-owned history use
//! [`installed_history`] and the free replay commands instead.
//!
//! Grouping, replay, and deferred mapping follow CodeMirror Commands 6.11.2.
//! See `docs/licenses/codemirror-commands.txt` for the upstream MIT notice.

use std::sync::Arc;

use codemirror_state::{
    EditError,
    utf16::{ChangeSet, EditorSelection, EditorState, Transaction, TransactionPlan},
};

mod config;
mod grouping;
mod installed;
mod journal;
mod replay;
mod selection;
mod wire;

pub use config::{
    HISTORY_CONFIG, HistoryConfig, HistoryPolicy, INSTALLED_HISTORY_CONFIG, InstalledHistoryConfig,
    InstalledHistoryPolicy, InstalledJoinToEvent, JoinContext, JoinToEvent, history,
};
pub use grouping::UpdateMetadata;
use installed::require_driver_state;
pub use installed::{
    HISTORY_FIELD, INVERTED_EFFECTS, InstalledEffectInverter, InstalledHistory, can_redo_selection,
    can_undo_selection, history_field_json, installed_history, redo, redo_depth, redo_selection,
    replay_number, undo, undo_depth, undo_selection,
};
use journal::{AcceptedEdit, Journal, RecordOptions};
pub use replay::HistoryUpdate;
use replay::{Inverters, apply_driver_candidate};

/// A UTF-16 editor state with bounded, delta-based edit history.
/// Do not use this driver with [`HISTORY_FIELD`]. Updates and replay reject
/// an installed starting or final snapshot with
/// [`codemirror_state::ConfigurationError::InvalidFieldData`].
#[derive(Debug)]
pub struct History {
    state: EditorState,
    journal: Journal,
    local_policy: HistoryPolicy,
    inverters: Inverters,
}

impl History {
    /// Create empty history. Use the state facet if it supplies inputs and
    /// the local settings otherwise. The local defaults are depth 100,
    /// delay 500 ms, and the adjacency join rule.
    pub fn new(state: EditorState) -> Self {
        Self {
            state,
            journal: Journal::default(),
            local_policy: HistoryPolicy::default(),
            inverters: Inverters::default(),
        }
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn undo_depth(&self) -> usize {
        self.journal.branch(false).depth()
    }

    pub fn redo_depth(&self) -> usize {
        self.journal.branch(true).depth()
    }

    /// Apply changes and an optional selection measured in the result.
    /// A recorded edit creates one undo step and clears redo, even if it
    /// replaces text with identical text. An unrecorded edit maps both branches
    /// and can remove steps that it overwrites. Neither kind adds a step for
    /// an empty change set. If a recorded selection-only update follows an
    /// edit, its start selection is used when replaying back to this side.
    /// An error leaves the state and both branches unchanged.
    pub fn update(
        &mut self,
        changes: &ChangeSet,
        selection: Option<EditorSelection>,
        add_to_history: bool,
    ) -> Result<(), EditError> {
        self.update_with_metadata(
            changes,
            selection,
            add_to_history,
            UpdateMetadata::default(),
        )
    }

    /// Set the local minimum depth per branch. The default is 100. If storing
    /// an edit event would leave more than `depth + 20` entries, discard the
    /// oldest entries to keep `depth + 2`. A selection-only base, if present,
    /// counts toward the limit. This setting applies only when the result
    /// state supplies no history facet inputs, and is not saved to history JSON.
    pub fn set_min_depth(&mut self, depth: usize) {
        self.local_policy.min_depth = depth;
    }

    /// Set the local maximum elapsed time (in milliseconds, exclusive) for a
    /// timed join. The default is 500. This setting applies only when the
    /// result state supplies no history facet inputs, and is not saved to JSON.
    pub fn set_new_group_delay(&mut self, milliseconds: u64) {
        self.local_policy.new_group_delay = milliseconds;
    }

    /// Replace the local adjacency rule for eligible timed edit joins. This
    /// applies only when the result state supplies no history facet inputs.
    /// The predicate receives the accepted forward changes, bound to the
    /// starting document's UTF-16 length, the update metadata, and whether
    /// the changes touch the previous edit. Return `true` to join.
    ///
    /// The predicate runs only for a recorded edit with a preceding nonempty
    /// edit, no intervening selection steps, and matching time and user-event
    /// checks. A composition continuation can still join if the predicate
    /// rejects it or is skipped. History JSON does not store the predicate.
    pub fn set_join_to_event(
        &mut self,
        join: impl Fn(&ChangeSet, UpdateMetadata<'_>, bool) -> bool + Send + Sync + 'static,
    ) {
        self.local_policy.joins = vec![Arc::new(move |context, adjacent| {
            Ok(join(&context.plan.changes, context.metadata, adjacent))
        })];
    }

    /// Apply accepted changes with caller-supplied grouping metadata. Within
    /// the delay, eligible edits can join under the configured join rule if
    /// no selection steps follow the previous edit. A selection step can
    /// join if its `select` event name and start-selection shape match the
    /// previous step. A timed `input.type.compose` continuation can join
    /// even when the delay or join rule disallows it, or after a selection
    /// step. Successful replay resets the grouping clock to zero.
    /// An error leaves the state, both branches, and grouping unchanged.
    pub fn update_with_metadata(
        &mut self,
        changes: &ChangeSet,
        selection: Option<EditorSelection>,
        add_to_history: bool,
        metadata: UpdateMetadata<'_>,
    ) -> Result<(), EditError> {
        require_driver_state(&self.state)?;
        let plan = TransactionPlan {
            selection,
            ..TransactionPlan::new(changes.clone())
        };
        let tr = apply_driver_candidate(plan.clone().prepare(&self.state))?;
        self.record(&plan, &tr, add_to_history, metadata)
    }

    fn record(
        &mut self,
        plan: &TransactionPlan,
        tr: &Transaction,
        add_to_history: bool,
        metadata: UpdateMetadata<'_>,
    ) -> Result<(), EditError> {
        let configured = tr.state.facet(&HISTORY_CONFIG)?;
        let policy = configured.as_ref().as_ref().unwrap_or(&self.local_policy);
        if add_to_history {
            let inverse_effects = self.inverters.run(&self.state, plan, tr);
            let context = JoinContext {
                start: &self.state,
                plan,
                transaction: tr,
                metadata,
            };
            self.journal.record(
                AcceptedEdit {
                    changes: &plan.changes,
                    inverse: &tr.inverse,
                    start_selection: &self.state.selection().into(),
                    inverse_effects,
                },
                RecordOptions {
                    explicit_selection: plan.selection.is_some(),
                    metadata,
                    min_depth: policy.min_depth,
                    new_group_delay: policy.new_group_delay,
                },
                |adjacent| policy.join_edit(&context, adjacent),
            )?;
        } else {
            self.journal.map(&plan.changes, metadata)?;
        }
        self.state.clone_from(&tr.state);
        Ok(())
    }

    /// Undo one edit group and return the applied changes for mapping markers.
    /// A group whose edits canceled can return an empty change set.
    /// `Ok(None)` means there is no edit to undo.
    pub fn undo(&mut self) -> Result<Option<ChangeSet>, EditError> {
        Ok(self.undo_transaction()?.map(|update| update.changes))
    }

    /// Redo one edit group and return the applied changes for mapping markers.
    /// Without a saved selection-only step, infer the caret from the selection
    /// before the edit, with association to the right of insertions.
    /// `Ok(None)` means there is no edit to redo.
    pub fn redo(&mut self) -> Result<Option<ChangeSet>, EditError> {
        Ok(self.redo_transaction()?.map(|update| update.changes))
    }

    /// Whether the top undo event has an undoable selection-only step.
    pub fn can_undo_selection(&self) -> bool {
        !self.journal.branch(false).selections_after().is_empty()
    }

    /// Whether the top redo event has a redoable selection-only step.
    pub fn can_redo_selection(&self) -> bool {
        !self.journal.branch(true).selections_after().is_empty()
    }

    /// Undo a selection-only step, or an edit if none is available on top.
    /// An empty returned change set means that no text changed.
    /// `Ok(None)` means there was no selection or edit to undo.
    pub fn undo_selection(&mut self) -> Result<Option<ChangeSet>, EditError> {
        Ok(self
            .undo_selection_transaction()?
            .map(|update| update.changes))
    }

    /// Redo a selection-only step, or an edit if none is available on top.
    /// An empty returned change set means that no text changed.
    /// `Ok(None)` means there was no selection or edit to redo.
    pub fn redo_selection(&mut self) -> Result<Option<ChangeSet>, EditError> {
        Ok(self
            .redo_selection_transaction()?
            .map(|update| update.changes))
    }
}
