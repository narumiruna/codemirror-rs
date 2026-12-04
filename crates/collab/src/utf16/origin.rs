//! Retained start and result state data for a queued local transaction.

use std::sync::{Arc, OnceLock, Weak};

use codemirror_state::utf16::{
    CandidateIdentity, EditorState, ResolvedState, StateContext, StateUpdate, Text, TransactionPlan,
};

use super::{ClientId, Replica, Update};
use crate::pending_history::{PendingHistory, PendingUpdate};

/// A local update's original accepted plan and its resolved unit states.
/// Later rebases and acknowledgements do not change these snapshots.
#[derive(Debug)]
pub struct TransactionContext {
    plan: TransactionPlan,
    candidate: Option<CandidateIdentity>,
    states: OnceLock<OriginStates>,
}

#[derive(Debug)]
struct OriginStates {
    start: ResolvedState,
    result: ResolvedState,
    start_revision: Option<ReplicaRevision>,
    result_revision: ReplicaRevision,
}

impl TransactionContext {
    pub(super) fn new(update: &StateUpdate<'_>) -> Self {
        Self {
            plan: update.transaction().clone(),
            candidate: Some(update.candidate_identity()),
            states: OnceLock::new(),
        }
    }

    pub(super) fn capture(
        self: &Arc<Self>,
        start: &EditorState,
        result: &EditorState,
        before: Option<&Replica>,
        after: &Replica,
    ) {
        self.states.get_or_init(|| OriginStates {
            start: start.capture_without::<Replica>(),
            result: result.capture_without::<Replica>(),
            start_revision: before.map(|replica| ReplicaRevision::new(replica, None)),
            result_revision: ReplicaRevision::new(after, Some(self)),
        });
    }

    pub fn transaction(&self) -> &TransactionPlan {
        &self.plan
    }

    /// Borrow the live start and result contexts during the field update that
    /// created this origin or another field update in the same evaluation.
    /// Returns `None` for any other candidate, including later transactions.
    /// The result resolves field and facet dependencies on demand; a cycle is
    /// still an error. For retained snapshots, use [`Self::start_state`] and
    /// [`Self::state`].
    pub fn states_in<'a>(
        &self,
        update: &'a StateUpdate<'_>,
    ) -> Option<(StateContext<'a>, StateContext<'a>)> {
        update
            .is_candidate(self.candidate.as_ref()?)
            .then(|| (update.start().context(), *update.state()))
    }

    /// Read the source document, selection, fields, and facet outputs.
    /// Live collaboration field values are not retained in this snapshot.
    pub fn start_state(&self) -> Option<StateContext<'_>> {
        Some(self.states.get()?.start.context())
    }

    /// Read the result of the original accepted edit, not the rebased one.
    /// The snapshot becomes available after all result fields and facets have
    /// resolved. Like [`Self::start_state`], it omits live replica fields.
    pub fn state(&self) -> Option<StateContext<'_>> {
        Some(self.states.get()?.result.context())
    }

    /// Confirmed authority coordinates at the start of the local edit. A
    /// transaction that installs the field has no starting revision.
    pub fn start_revision(&self) -> Option<&ReplicaRevision> {
        self.states.get()?.start_revision.as_ref()
    }

    /// Confirmed authority coordinates and send queue after the local edit.
    /// The result queue includes the update that owns this origin.
    pub fn revision(&self) -> Option<&ReplicaRevision> {
        Some(&self.states.get()?.result_revision)
    }
}

/// Replica coordinates at the start or result of an original transaction.
#[derive(Debug)]
pub struct ReplicaRevision {
    client_id: ClientId,
    version: usize,
    text: Option<Text>,
    history: PendingHistory<Update>,
    // The historical result includes its own update but must not retain itself.
    appended: Option<(Update, Weak<TransactionContext>)>,
}

impl ReplicaRevision {
    fn new(replica: &Replica, owner: Option<&Arc<TransactionContext>>) -> Self {
        let history = replica
            .pending_history
            .as_ref()
            .expect("installed replica records history");
        let (history, appended) = match owner {
            None => (history.clone(), None),
            Some(owner) => {
                let (prefix, entry) = history.last_append().expect("a local update was appended");
                let mut entry = entry.clone();
                debug_assert!(
                    entry
                        .origin
                        .as_ref()
                        .is_some_and(|origin| Arc::ptr_eq(origin, owner))
                );
                entry.origin = None;
                (prefix.clone(), Some((entry, Arc::downgrade(owner))))
            }
        };
        Self {
            client_id: replica.client_id_lossless().clone(),
            version: replica.synced_version(),
            text: replica.synced_text().cloned(),
            history,
            appended,
        }
    }

    /// Rebuild the ordered historical queue with its original local contexts.
    pub fn sendable_updates(&self) -> Vec<Update> {
        let mut updates = self.history.updates();
        if let Some((entry, owner)) = &self.appended {
            let mut entry = entry.clone();
            entry.origin = Some(owner.upgrade().expect("borrowed origin"));
            updates.push(entry);
        }
        updates
    }

    /// Read a well-formed ID as a Rust string, or return `None`.
    pub fn client_id(&self) -> Option<&str> {
        self.client_id.as_str()
    }

    /// Read the exact client ID, including any unpaired surrogates.
    pub fn client_id_lossless(&self) -> &ClientId {
        &self.client_id
    }

    pub fn synced_version(&self) -> usize {
        self.version
    }

    /// The confirmed text at this revision. Returns `None` if a pinned
    /// receipt could not track the authority history. See [`Replica::synced_text`].
    pub fn synced_text(&self) -> Option<&Text> {
        self.text.as_ref()
    }
}

impl PendingUpdate for Update {
    fn take_origin_histories(mut self) -> [Option<PendingHistory<Self>>; 2] {
        self.origin
            .take()
            .and_then(Arc::into_inner)
            .and_then(|origin| origin.states.into_inner())
            .map_or([None, None], |states| {
                [
                    states.start_revision.map(|revision| revision.history),
                    Some(states.result_revision.history),
                ]
            })
    }
}

#[cfg(test)]
mod tests {
    use codemirror_state::utf16::{ChangeSet, EditorSelection, StateEffectType, TextInput};

    use super::*;

    #[test]
    fn dropping_the_retained_tail_releases_a_long_unit_history() {
        const COUNT: usize = 8_192;
        let state = EditorState::new_with_config(
            TextInput::Units(&[0xd800]),
            EditorSelection::single(1, 1),
            Default::default(),
        )
        .unwrap();
        let mut replica = Replica::new("a", 7, state.text().clone());
        replica.pending_history = Some(PendingHistory::default());
        let changes = ChangeSet::of(1, []).unwrap();
        let marker = StateEffectType::new().of(());
        for _ in 0..COUNT {
            let origin = Arc::new(TransactionContext {
                plan: TransactionPlan::new(changes.clone()),
                candidate: None,
                states: OnceLock::new(),
            });
            replica.record(
                changes.clone(),
                vec![marker.clone()],
                state.text().clone(),
                Some(origin.clone()),
            );
            origin.capture(&state, &state, None, &replica);
            assert_eq!(Arc::strong_count(&replica.pending), 1);
        }
        let first = Arc::downgrade(replica.pending[0].origin.as_ref().unwrap());
        let tail = replica.pending.last().unwrap().clone();
        let last = Arc::downgrade(tail.origin.as_ref().unwrap());
        drop(replica);
        drop(state);
        let revision = tail.origin_context().unwrap().revision().unwrap();
        assert_eq!(revision.synced_version(), 7);
        let queue = revision.sendable_updates();
        assert_eq!(queue.len(), COUNT);
        assert!(Weak::ptr_eq(
            &Arc::downgrade(queue[0].origin.as_ref().unwrap()),
            &first
        ));
        drop(queue);
        drop(tail);
        assert!(first.upgrade().is_none());
        assert!(last.upgrade().is_none());
    }
}
