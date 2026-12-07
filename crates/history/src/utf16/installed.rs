//! Immutable history field and source-bound commands for UTF-16 state.

use std::sync::{Arc, LazyLock};

use codemirror_state::{
    AnnotationType, ConfigurationError, EditError, Transaction as ByteTransaction,
    utf16::{
        CandidateUpdate, EditorState, Extension, Facet, JsonField, PreparedTransaction,
        SnapshotIdentity, StateEffect, StateField, StateFieldOptions, numeric,
    },
};
use serde_json::value::RawValue;

use super::{
    INSTALLED_HISTORY_CONFIG, InstalledHistoryConfig, UpdateMetadata,
    journal::{AcceptedEdit, Journal, RecordOptions, ReplayStep},
};

/// Produce effects for the inverse of an accepted candidate. The callback
/// can read noncyclic result values but cannot start a transaction on the
/// borrowed result. It can run on a candidate that a hook later discards.
pub type InstalledEffectInverter =
    dyn Fn(&CandidateUpdate<'_>) -> Result<Vec<StateEffect>, ConfigurationError> + Send + Sync;

type EffectInverters = Vec<Arc<InstalledEffectInverter>>;

/// Effect inverters for the installed field, read from the starting state
/// in extension precedence order. Replays also run these inverters.
pub static INVERTED_EFFECTS: LazyLock<Facet<Arc<InstalledEffectInverter>, EffectInverters>> =
    LazyLock::new(|| {
        Facet::define(
            |inputs: &[&Arc<InstalledEffectInverter>]| {
                inputs.iter().map(|&value| value.clone()).collect()
            },
            |_| {},
        )
    });

/// The value of the installed history field. It contains deltas and
/// selections, not an editor snapshot or a live resolver.
#[derive(Clone, Debug, Default)]
pub struct InstalledHistory(Journal);

impl InstalledHistory {
    pub fn undo_depth(&self) -> usize {
        self.0.branch(false).depth()
    }

    pub fn redo_depth(&self) -> usize {
        self.0.branch(true).depth()
    }

    pub fn can_undo_selection(&self) -> bool {
        !self.0.branch(false).selections_after().is_empty()
    }

    pub fn can_redo_selection(&self) -> bool {
        !self.0.branch(true).selections_after().is_empty()
    }
}

/// Installed `historyField` for Commands 6.11.2, computed during normal
/// field resolution. Use [`installed_history`] to register it with policy.
pub static HISTORY_FIELD: LazyLock<StateField<InstalledHistory>> = LazyLock::new(|| {
    StateField::define_candidate_shared(
        |_| Ok(Arc::new(InstalledHistory::default())),
        |previous, tr| {
            let next = update(previous, tr).map_err(field_error)?;
            Ok(if next.0.unchanged_from(&previous.0) {
                previous.clone()
            } else {
                Arc::new(next)
            })
        },
        StateFieldOptions::default(),
    )
});

/// Install the history field and contribute policy for its grouping.
/// Use the free replay commands with this field, not [`super::History`].
pub fn installed_history(config: InstalledHistoryConfig) -> Extension {
    Extension::group([
        (&*HISTORY_FIELD).into(),
        INSTALLED_HISTORY_CONFIG.of(config),
    ])
}

/// Number of undoable edits. A state without history has depth zero.
pub fn undo_depth(state: &EditorState) -> Result<usize, ConfigurationError> {
    Ok(state.field(&HISTORY_FIELD)?.map_or(0, |h| h.undo_depth()))
}

/// Number of redoable edits. A state without history has depth zero.
pub fn redo_depth(state: &EditorState) -> Result<usize, ConfigurationError> {
    Ok(state.field(&HISTORY_FIELD)?.map_or(0, |h| h.redo_depth()))
}

/// Whether the next selection undo restores a selection, not an edit.
pub fn can_undo_selection(state: &EditorState) -> Result<bool, ConfigurationError> {
    Ok(state
        .field(&HISTORY_FIELD)?
        .is_some_and(|h| h.can_undo_selection()))
}

/// Whether the next selection redo restores a selection, not an edit.
pub fn can_redo_selection(state: &EditorState) -> Result<bool, ConfigurationError> {
    Ok(state
        .field(&HISTORY_FIELD)?
        .is_some_and(|h| h.can_redo_selection()))
}

/// Name the installed history field for editor-state JSON. Restore using the
/// same document and line separator. The codec omits effects and policy.
pub fn history_field_json(name: impl Into<String>) -> JsonField {
    HISTORY_FIELD.json(
        name,
        |history, _| {
            RawValue::from_string(history.0.to_json())
                .map_err(|_| ConfigurationError::InvalidFieldData)
        },
        |value, state| {
            Journal::from_json(state.text().len(), value.get())
                .map(InstalledHistory)
                .map_err(|_| ConfigurationError::InvalidFieldData)
        },
    )
}

enum ReplaySource {
    Checked(SnapshotIdentity),
    Number(numeric::SnapshotIdentity),
}
impl ReplaySource {
    fn matches(&self, tr: &CandidateUpdate<'_>) -> bool {
        match (self, tr.number_start()) {
            (Self::Number(id), Some(s)) => id.matches(s),
            (Self::Checked(id), None) => id.matches(tr.start()),
            _ => false,
        }
    }
}
struct ReplayMarker {
    source: ReplaySource,
    step: ReplayStep,
}

static FROM_HISTORY: LazyLock<AnnotationType<ReplayMarker>> = LazyLock::new(AnnotationType::new);

fn field_error(error: EditError) -> ConfigurationError {
    match error {
        EditError::Configuration(error) => error,
        _ => ConfigurationError::InvalidFieldData,
    }
}

fn update(
    previous: &InstalledHistory,
    tr: &CandidateUpdate<'_>,
) -> Result<InstalledHistory, EditError> {
    let plan = tr.transaction();
    let policy = tr.state().facet(&INSTALLED_HISTORY_CONFIG)?;
    let replay = plan
        .annotation(&FROM_HISTORY)
        .filter(|marker| marker.source.matches(tr));
    // Direct, unstamped Rust plans are grouping boundaries. Read only the
    // metadata on the candidate; never read a clock during field evaluation.
    let metadata = UpdateMetadata::from_plan(plan);
    let mut next = previous.0.clone();
    if replay.is_none()
        && plan.annotation(ByteTransaction::add_to_history_annotation()) == Some(&false)
    {
        next.map(&plan.changes, metadata)?;
    } else {
        let mut inverse_effects = Vec::new();
        let (inverters, start_selection) = match tr.number_start() {
            Some(s) => (
                s.facet(&INVERTED_EFFECTS)?,
                s.snapshot().selection().clone().try_into()?,
            ),
            None => (
                tr.start().facet(&INVERTED_EFFECTS)?,
                tr.start().selection().into(),
            ),
        };
        for invert in inverters.iter() {
            inverse_effects.extend(invert(tr)?);
        }
        let accepted = AcceptedEdit {
            changes: &plan.changes,
            inverse: tr.inverse(),
            start_selection: &start_selection,
            inverse_effects,
        };
        if let Some(marker) = replay {
            next.commit_replay(&marker.step, accepted, policy.min_depth);
        } else {
            next.record(
                accepted,
                RecordOptions {
                    explicit_selection: plan.selection.is_some()
                        || plan.pending_selection.is_some(),
                    metadata,
                    min_depth: policy.min_depth,
                    new_group_delay: policy.new_group_delay,
                },
                |adjacent| policy.join_edit(tr, adjacent),
            )?;
        }
    }
    Ok(InstalledHistory(next))
}

/// Prepare an edit undo. Return `None` when there is no installed edit to
/// undo or the state is read-only. Edit replay bypasses filters, but runs
/// extenders. Apply the returned candidate directly to keep its result cache.
pub fn undo(state: &EditorState) -> Result<Option<PreparedTransaction<'_>>, EditError> {
    replay(state, false, false)
}

/// Prepare an edit redo under the same rules as [`undo`].
pub fn redo(state: &EditorState) -> Result<Option<PreparedTransaction<'_>>, EditError> {
    replay(state, true, false)
}

/// Prepare selection undo or fall back to edit undo. Selection replay runs
/// filters and extenders. Edit fallback skips filters, not extenders.
pub fn undo_selection(state: &EditorState) -> Result<Option<PreparedTransaction<'_>>, EditError> {
    replay(state, false, true)
}

/// Prepare selection redo or fall back to edit redo. See [`undo_selection`].
pub fn redo_selection(state: &EditorState) -> Result<Option<PreparedTransaction<'_>>, EditError> {
    replay(state, true, true)
}

fn replay(
    state: &EditorState,
    redo: bool,
    only_selection: bool,
) -> Result<Option<PreparedTransaction<'_>>, EditError> {
    if !only_selection && state.read_only() {
        return Ok(None);
    }
    let Some(history) = state.field(&HISTORY_FIELD)? else {
        return Ok(None);
    };
    let journal = &history.0;
    let Some(plan) = journal.plan_replay(redo, only_selection, &state.selection().into())? else {
        return Ok(None);
    };
    let request = plan.request(journal);
    let annotations = [FROM_HISTORY.of(ReplayMarker {
        source: ReplaySource::Checked(state.snapshot_identity()),
        step: plan.into_step(journal),
    })];
    state
        .prepare_transaction(&[request.spec(redo, &annotations)])
        .map(Some)
}

/// Prepare a replay for a Number view without replacing its selection by checked offsets.
pub fn replay_number(
    state: &numeric::EditorState,
    redo: bool,
    only_selection: bool,
) -> Result<Option<numeric::PreparedTransaction<'_>>, numeric::Error> {
    if !only_selection && *state.facet(&codemirror_state::utf16::READ_ONLY)? {
        return Ok(None);
    }
    let Some(history) = state.field(&HISTORY_FIELD) else {
        return Ok(None);
    };
    let journal = &history.0;
    let Some(plan) = journal.plan_replay(
        redo,
        only_selection,
        &state.snapshot().selection().clone().try_into()?,
    )?
    else {
        return Ok(None);
    };
    let request = plan.request(journal);
    let spec = request.spec(redo, &[]);
    let changes = match spec.changes {
        Some(codemirror_state::utf16::TransactionChanges::Prepared(set)) => set.into(),
        None => numeric::ChangeSet::replace(
            state.snapshot().text().length(),
            0.,
            0.,
            Default::default(),
        )?,
        _ => unreachable!("history uses prepared changes"),
    };
    let filter = !spec.unfiltered;
    let mut transaction = numeric::TransactionPlan::new(changes);
    transaction.selection = spec
        .selection
        .map(Into::into)
        .or_else(|| spec.pending_selection.map(|s| s.as_numeric().clone()));
    transaction.effects = spec.effects.to_vec();
    transaction.scroll_into_view = spec.scroll_into_view;
    transaction
        .annotations
        .push(ByteTransaction::user_event_annotation().of(spec.user_event.unwrap().into()));
    transaction.annotations.push(FROM_HISTORY.of(ReplayMarker {
        source: match state.to_checked() {
            Ok(s) => ReplaySource::Checked(s.snapshot_identity()),
            Err(_) => ReplaySource::Number(state.snapshot_identity()),
        },
        step: plan.into_step(journal),
    }));
    state
        .prepare_transaction(
            [(
                codemirror_state::TransactionCoordinates::Original,
                transaction,
            )],
            filter,
        )
        .map(Some)
}

pub(super) fn require_driver_state(state: &EditorState) -> Result<(), ConfigurationError> {
    if state.field(&HISTORY_FIELD)?.is_some() {
        return Err(ConfigurationError::InvalidFieldData);
    }
    Ok(())
}
