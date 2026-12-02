//! Collaboration in UTF-16 code units, including lone surrogates.
//!
//! [`Authority`] accepts ordered updates and keeps a versioned log. [`Replica`]
//! applies contiguous batches from a trusted authority. The host assigns and
//! authenticates distinct client IDs, carries versions and payloads, and decides
//! when to submit and deliver batches. Change JSON encodes text edits only. Hosts
//! can exchange typed shared effects in updates, but this module does not define
//! a transport or an effect codec.
//! Install [`fn@collab`] for an editor state that can reconfigure its client ID
//! and sharing policy, or use [`Collab`] for a fixed, separately owned field.
//!
//! Acceptance and receipt transforms follow `@codemirror/collab` 6.1.1, with
//! additional validation. See `docs/licenses/codemirror-collab.txt` for the
//! upstream MIT notice.

use std::{collections::HashSet, sync::Arc};

use codemirror_state::{
    EditError, SerializationError,
    utf16::{ChangeDesc, ChangeSet, StateEffect, Text, TransactionPlan},
};

use crate::pending_history::PendingHistory;

mod authority;
mod install;
mod origin;
pub use authority::{
    Authority, AuthorityError, AuthorityUpdate, UpdateDescription, rebase_pinned_updates,
    rebase_updates, rebase_updates_described, rebase_updates_mixed,
};
pub use install::{
    Collab, CollabConfig, collab, collab_state, get_client_id, get_synced_version,
    receive_pinned_updates, receive_updates, sendable_updates,
};
pub use origin::{ReplicaRevision, TransactionContext};

/// One update in the exact UTF-16 coordinates of its base document.
/// Shared effects use positions in the result of this update.
#[derive(Clone, Debug)]
pub struct Update {
    client_id: String,
    changes: ChangeSet,
    effects: Vec<StateEffect>,
    origin: Option<Arc<TransactionContext>>,
}

impl Update {
    pub fn new(client_id: impl Into<String>, changes: ChangeSet) -> Self {
        Self {
            client_id: client_id.into(),
            changes,
            effects: Vec::new(),
            origin: None,
        }
    }

    /// Attach shared effects in this update's result coordinates.
    pub fn with_effects(mut self, effects: impl IntoIterator<Item = StateEffect>) -> Self {
        self.effects = effects.into_iter().collect();
        self
    }

    /// The effects that travel with this update, not encoded in change JSON.
    pub fn effects(&self) -> &[StateEffect] {
        &self.effects
    }

    /// Decode the raw `changes` JSON value, not the update envelope.
    pub fn from_changes_json(
        client_id: impl Into<String>,
        changes: &str,
    ) -> Result<Self, SerializationError> {
        Ok(Self::new(client_id, ChangeSet::from_json(changes)?))
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// Use [`ChangeSet::to_json`] to encode the lossless `changes` payload.
    pub fn changes(&self) -> &ChangeSet {
        &self.changes
    }

    /// The accepted plan that queued this local update. Client rebasing
    /// preserves it in its original coordinates. Authority updates omit it.
    pub fn origin(&self) -> Option<&TransactionPlan> {
        self.origin_context().map(TransactionContext::transaction)
    }

    /// Original plan and resolved state snapshots for an installed editor
    /// update. Raw replica edits and updates received from wire have no origin.
    pub fn origin_context(&self) -> Option<&TransactionContext> {
        self.origin.as_deref()
    }

    fn rebase(&self, changes: ChangeSet, mapping: &ChangeDesc) -> Self {
        Self {
            client_id: self.client_id.clone(),
            changes,
            effects: StateEffect::map_all(&self.effects, mapping),
            origin: self.origin.clone(),
        }
    }
}

/// Equality compares shared effects by type and value identity.
impl PartialEq for Update {
    fn eq(&self, other: &Self) -> bool {
        self.client_id == other.client_id
            && self.changes == other.changes
            && self.effects.len() == other.effects.len()
            && self
                .effects
                .iter()
                .zip(&other.effects)
                .all(|(a, b)| a.same_value(b))
    }
}

impl Eq for Update {}

/// Effects and visible changes accepted from the authority. Change positions
/// refer to the visible text before receipt, including pending local edits.
/// Effects use positions in the resulting visible text.
#[derive(Clone, Debug)]
pub struct Receipt {
    pub changes: ChangeSet,
    pub effects: Vec<StateEffect>,
    /// The batch contained an update from a peer, even if it changed no text.
    pub has_peer_updates: bool,
}

/// A rejected receipt. Rejection does not change the replica.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplicaError {
    Edit(EditError),
    Json(SerializationError),
    UnexpectedVersion { expected: usize, received: usize },
    VersionOverflow,
    UnexpectedAcknowledgement,
    MismatchedAcknowledgement,
    NotConfigured,
    StateMismatch,
}

impl From<EditError> for ReplicaError {
    fn from(error: EditError) -> Self {
        Self::Edit(error)
    }
}

#[derive(Clone, Copy)]
enum EchoMatching {
    Exact,
    QueueHeadId,
}

impl EchoMatching {
    fn exact(self) -> bool {
        matches!(self, Self::Exact)
    }
}

/// One client with confirmed text and an ordered queue of optimistic edits.
#[derive(Clone, Debug)]
pub struct Replica {
    client_id: String,
    version: usize,
    synced: Text,
    text: Text,
    local_ids: Arc<HashSet<String>>,
    pending: Arc<Vec<Update>>,
    pending_history: Option<PendingHistory<Update>>,
}

impl Replica {
    /// Start with the authority text at `start_version` and no pending edits.
    pub fn new(client_id: impl Into<String>, start_version: usize, text: Text) -> Self {
        let client_id = client_id.into();
        Self {
            local_ids: Arc::new([client_id.clone()].into()),
            client_id,
            version: start_version,
            synced: text.clone(),
            text,
            pending: Arc::new(Vec::new()),
            pending_history: None,
        }
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn synced_version(&self) -> usize {
        self.version
    }

    /// The text at the synced version, before applying the pending queue.
    pub fn synced_text(&self) -> &Text {
        &self.synced
    }

    /// The visible text, including all pending edits.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Unconfirmed updates in order, starting at the synced version. Each
    /// update is based on the result of the previous one. Sending does not
    /// remove them. Track in-flight payloads separately because a receipt
    /// can rebase this queue.
    pub fn sendable_updates(&self) -> &[Update] {
        &self.pending
    }

    /// Apply edits measured against the current visible text. Queue nonempty
    /// changes, even if a replacement inserts the same units it removed.
    pub fn apply_local(&mut self, changes: ChangeSet) -> Result<(), EditError> {
        self.apply_local_with_effects(changes, Vec::new())
    }

    /// Apply local changes and queue the supplied shared effects. An
    /// effect-only update still enters the pending queue.
    pub fn apply_local_with_effects(
        &mut self,
        changes: ChangeSet,
        effects: Vec<StateEffect>,
    ) -> Result<(), EditError> {
        let text = changes.apply(&self.text)?;
        self.record(changes, effects, text, None);
        Ok(())
    }

    fn record(
        &mut self,
        changes: ChangeSet,
        effects: Vec<StateEffect>,
        text: Text,
        origin: Option<Arc<TransactionContext>>,
    ) {
        if !changes.is_empty() || !effects.is_empty() {
            self.remember_local_id();
            let update = Update {
                client_id: self.client_id.clone(),
                changes,
                effects,
                origin,
            };
            if let Some(history) = &mut self.pending_history {
                history.append(update.clone());
            }
            Arc::make_mut(&mut self.pending).push(update);
        }
        self.text = text;
    }

    fn remember_local_id(&mut self) {
        if !self.local_ids.contains(&self.client_id) {
            Arc::make_mut(&mut self.local_ids).insert(self.client_id.clone());
        }
    }

    /// Decode all `(client_id, raw changes JSON)` pairs before applying the batch.
    /// The host must validate the envelope. This text-only convenience method
    /// does not decode or return shared effects.
    pub fn receive_updates_json(
        &mut self,
        from_version: usize,
        updates: &[(&str, &str)],
    ) -> Result<(), ReplicaError> {
        let updates = updates
            .iter()
            .map(|&(id, json)| Update::from_changes_json(id, json))
            .collect::<Result<Vec<_>, _>>()
            .map_err(ReplicaError::Json)?;
        self.receive_updates(from_version, &updates)
    }

    /// Apply one contiguous authority batch and rebase the remaining local edits.
    /// An own echo must match the next pending edit after mapping over earlier
    /// updates in the batch. It must retain the same section boundaries and
    /// inserted units, including logical line breaks. JSON spelling can differ.
    /// An unexpected own echo or invalid batch leaves both texts, the version,
    /// and the pending queue unchanged.
    ///
    /// Authority and client rebases can depend on batch boundaries. For stale
    /// acceptance, the host must deliver a history consistent with the rebase
    /// used to produce the echoes. See [`Authority::accept_updates`].
    pub fn receive_updates(
        &mut self,
        from_version: usize,
        updates: &[Update],
    ) -> Result<(), ReplicaError> {
        self.receive_updates_with_effects(from_version, updates)
            .map(drop)
    }

    /// Receive a contiguous batch and return the mapped peer effects.
    /// Own echoes retire local updates without replaying their effects.
    pub fn receive_updates_with_effects(
        &mut self,
        from_version: usize,
        updates: &[Update],
    ) -> Result<Receipt, ReplicaError> {
        let (next, receipt) = self.prepare_receipt(from_version, updates, EchoMatching::Exact)?;
        *self = next;
        Ok(receipt)
    }

    /// Receive an ordered batch using Collab 6.1.1's queue-head ID matching.
    /// A matching ID acknowledges the original local edit regardless of the
    /// echo's inserted units or wire sections. Other entries are peer edits,
    /// even if the current client once used their ID. Version, length, and
    /// edit errors still reject the entire batch.
    ///
    /// Use only with trusted, compatible authority traffic. If an echo
    /// contains a different edit, the visible text can differ from the
    /// confirmed text, as upstream replicas can diverge. Use
    /// [`Self::receive_updates_with_effects`] to require exact echoes.
    pub fn receive_pinned_updates(
        &mut self,
        from_version: usize,
        updates: &[Update],
    ) -> Result<Receipt, ReplicaError> {
        let (next, receipt) =
            self.prepare_receipt(from_version, updates, EchoMatching::QueueHeadId)?;
        *self = next;
        Ok(receipt)
    }

    fn prepare_receipt(
        &self,
        from_version: usize,
        updates: &[Update],
        matching: EchoMatching,
    ) -> Result<(Self, Receipt), ReplicaError> {
        if from_version != self.version {
            return Err(ReplicaError::UnexpectedVersion {
                expected: self.version,
                received: from_version,
            });
        }
        let version = self
            .version
            .checked_add(updates.len())
            .ok_or(ReplicaError::VersionOverflow)?;
        let mut synced = self.synced.clone();
        let mut pending = self.pending.as_slice();
        let mut remote: Option<ChangeSet> = None;
        let mut has_peer_effects = false;

        // Collab 6.1.1 receipt order: compose peers, and move the accumulated
        // remote edit over each acknowledged local edit before continuing.
        for update in updates {
            synced = update.changes.apply(&synced)?;
            if let Some((next, rest)) = pending.split_first()
                && next.client_id == update.client_id
            {
                if matching.exact() {
                    let matches = match &remote {
                        Some(remote) => next.changes.map(remote, false)? == update.changes,
                        None => next.changes == update.changes,
                    };
                    if !matches {
                        return Err(ReplicaError::MismatchedAcknowledgement);
                    }
                }
                if let Some(remote) = &mut remote {
                    *remote = remote.map(&next.changes, true)?;
                }
                pending = rest;
            } else if matching.exact() && self.local_ids.contains(&update.client_id) {
                return Err(ReplicaError::UnexpectedAcknowledgement);
            } else {
                has_peer_effects |= !update.effects.is_empty();
                remote = Some(match remote {
                    Some(changes) => changes.compose(&update.changes)?,
                    None => update.changes.clone(),
                });
            }
        }

        let mut pending_maps = Vec::new();
        let has_peer_updates = remote.is_some();
        let changes = if let Some(mut remote) = remote {
            for update in pending {
                let changes = update.changes.map(&remote, false)?;
                remote = remote.map(&update.changes, true)?;
                pending_maps.push((changes, remote.desc().clone()));
            }
            remote
        } else {
            ChangeSet::of(self.text.len(), [])?
        };
        let text = changes.apply(&self.text)?;
        let over_pending = if has_peer_effects && !pending.is_empty() {
            let length = if matching.exact() {
                synced.len()
            } else {
                pending_maps[0].0.length()
            };
            let start = ChangeSet::of(length, [])?;
            Some(
                pending_maps
                    .iter()
                    .try_fold(start, |set, (changes, _)| set.compose(changes))?,
            )
        } else {
            None
        };

        // Check the full batch and its resulting geometry before running any
        // effect mapper. A bad later echo must not run an earlier callback.
        let mut effects = Vec::new();
        let mut echoes = self.pending[..self.pending.len() - pending.len()]
            .iter()
            .peekable();
        for update in updates {
            effects = StateEffect::map_all(&effects, update.changes.desc());
            if echoes
                .peek()
                .is_some_and(|echo| echo.client_id == update.client_id)
            {
                echoes.next();
            } else {
                effects.extend(update.effects.iter().cloned());
            }
        }
        let pending = if has_peer_updates {
            pending
                .iter()
                .zip(pending_maps)
                .map(|(update, (changes, mapping))| {
                    // Even a fully overwritten edit stays queued until echoed.
                    let mut mapped = update.rebase(changes, &mapping);
                    mapped.client_id.clone_from(&self.client_id);
                    mapped
                })
                .collect()
        } else {
            pending.to_vec()
        };
        if let Some(over) = over_pending {
            effects = StateEffect::map_all(&effects, over.desc());
        }
        let pending = Arc::new(pending);
        let pending_history = self
            .pending_history
            .as_ref()
            .map(|_| PendingHistory::base(&pending));
        let mut next = Self {
            client_id: self.client_id.clone(),
            version,
            synced,
            text,
            local_ids: self.local_ids.clone(),
            pending,
            pending_history,
        };
        if has_peer_updates && !next.pending.is_empty() {
            next.remember_local_id();
        }
        Ok((
            next,
            Receipt {
                changes,
                effects,
                has_peer_updates,
            },
        ))
    }
}
