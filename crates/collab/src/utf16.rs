//! Collaboration in UTF-16 code units, including lone surrogates.
//!
//! [`Authority`] accepts ordered updates and keeps a versioned log. [`Replica`]
//! applies contiguous batches from a trusted authority. The host assigns and
//! authenticates distinct client IDs, carries versions and payloads, and decides
//! when to submit and deliver batches. Use [`ClientId`] for IDs with unpaired
//! surrogates. Change JSON encodes text edits only. Hosts
//! can exchange typed shared effects in updates, but this module does not define
//! a transport or an effect codec.
//! Install [`fn@collab`] for an editor state that can reconfigure its client ID
//! and sharing policy, or use [`Collab`] for a fixed, separately owned field.
//! Use [`SharedEffectType`] when a mapper needs inserted text during pinned
//! collaboration maps.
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
mod client_id;
mod effects;
mod install;
mod origin;
pub use authority::{
    Authority, AuthorityError, AuthorityUpdate, UpdateDescription, rebase_pinned_updates,
    rebase_pinned_updates_borrowed, rebase_updates, rebase_updates_described, rebase_updates_mixed,
};
pub use client_id::ClientId;
pub use codemirror_state::utf16::EffectMapping;
pub use effects::SharedEffectType;
pub use install::{
    Collab, CollabConfig, collab, collab_state, get_client_id, get_client_id_lossless,
    get_synced_version, prepare_pinned_updates, receive_pinned_updates, receive_updates,
    sendable_updates,
};
pub use origin::{ReplicaRevision, TransactionContext};

/// One update in the exact UTF-16 coordinates of its base document.
/// Shared effects use positions in the result of this update.
#[derive(Clone, Debug)]
pub struct Update {
    client_id: ClientId,
    changes: ChangeSet,
    effects: Option<Vec<StateEffect>>,
    origin: Option<Arc<TransactionContext>>,
}

impl Update {
    /// Create an update with no effects payload.
    pub fn new(client_id: impl Into<String>, changes: ChangeSet) -> Self {
        Self::new_with_client_id(ClientId::from(client_id.into()), changes)
    }

    /// Create an update with an exact client ID and no effects payload.
    pub fn new_with_client_id(client_id: ClientId, changes: ChangeSet) -> Self {
        Self {
            client_id,
            changes,
            effects: None,
            origin: None,
        }
    }

    /// Attach a shared effects list in this update's result coordinates.
    /// An empty list is distinct from an omitted list in [`Self::effects_payload`].
    pub fn with_effects(mut self, effects: impl IntoIterator<Item = StateEffect>) -> Self {
        self.effects = Some(effects.into_iter().collect());
        self
    }

    /// Shared effects, not encoded in change JSON. An omitted list gives an empty slice.
    pub fn effects(&self) -> &[StateEffect] {
        self.effects_payload().unwrap_or_default()
    }

    /// The optional effects list for the update envelope.
    /// `None` means the list was omitted. `Some` can contain an empty slice,
    /// including when rebasing drops all effects from a supplied list.
    pub fn effects_payload(&self) -> Option<&[StateEffect]> {
        self.effects.as_deref()
    }

    /// Decode the raw `changes` JSON value, not the update envelope.
    /// The result omits the effects list until one is attached.
    pub fn from_changes_json(
        client_id: impl Into<String>,
        changes: &str,
    ) -> Result<Self, SerializationError> {
        Ok(Self::new(client_id, ChangeSet::from_json(changes)?))
    }

    /// Read a well-formed ID as a Rust string, or return `None`.
    pub fn client_id(&self) -> Option<&str> {
        self.client_id.as_str()
    }

    /// Read the exact client ID, including any unpaired surrogates.
    pub fn client_id_lossless(&self) -> &ClientId {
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

    fn rebase(&self, changes: ChangeSet, mapping: EffectMapping<'_>) -> Self {
        Self {
            client_id: self.client_id.clone(),
            changes,
            effects: self
                .effects_payload()
                .map(|effects| mapping.map_effects(effects)),
            origin: self.origin.clone(),
        }
    }
}

/// Equality compares shared effects by type and value identity. An omitted
/// effects list compares equal to an explicit empty list.
impl PartialEq for Update {
    fn eq(&self, other: &Self) -> bool {
        let effects = self.effects();
        let other_effects = other.effects();
        self.client_id == other.client_id
            && self.changes == other.changes
            && effects.len() == other_effects.len()
            && effects
                .iter()
                .zip(other_effects)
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
    UnexpectedVersion {
        expected: usize,
        received: usize,
    },
    VersionOverflow,
    /// An earlier pinned receipt could not advance the confirmed text.
    UnknownSyncedText,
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

    fn map_incoming(self, effects: &mut Vec<StateEffect>, update: &Update, own: bool) {
        *effects = self
            .effect_mapping(EffectMapping::Full(&update.changes))
            .map_effects(effects);
        if !own {
            effects.extend_from_slice(update.effects());
        }
    }

    fn map(
        self,
        local: &ChangeSet,
        over: &ChangeDesc,
        before: bool,
    ) -> Result<ChangeSet, EditError> {
        if !self.exact() && over.is_empty() {
            return Ok(local.clone());
        }
        local.map_desc(over, before)
    }

    fn compose(self, first: ChangeSet, next: &ChangeSet) -> Result<ChangeSet, EditError> {
        if !self.exact() {
            if first.is_empty() {
                return Ok(next.clone());
            }
            if next.is_empty() {
                return Ok(first);
            }
        }
        first.compose(next)
    }

    fn compose_pending<'a>(
        self,
        length: usize,
        mut changes: impl Iterator<Item = &'a ChangeSet>,
    ) -> Result<ChangeSet, EditError> {
        changes.try_fold(ChangeSet::of(length, [])?, |set, changes| {
            self.compose(set, changes)
        })
    }
}

/// One client with an ordered queue of optimistic edits and tracked authority text.
#[derive(Clone, Debug)]
pub struct Replica {
    client_id: ClientId,
    version: usize,
    synced: Option<Text>,
    text: Text,
    local_ids: Arc<HashSet<ClientId>>,
    pending: Arc<Vec<Update>>,
    pending_history: Option<PendingHistory<Update>>,
}

impl Replica {
    /// Start with the authority text at `start_version` and no pending edits.
    pub fn new(client_id: impl Into<String>, start_version: usize, text: Text) -> Self {
        Self::new_with_client_id(ClientId::from(client_id.into()), start_version, text)
    }

    /// Start with the exact client ID, authority text and initial version.
    pub fn new_with_client_id(client_id: ClientId, start_version: usize, text: Text) -> Self {
        Self {
            local_ids: Arc::new([client_id.clone()].into()),
            client_id,
            version: start_version,
            synced: Some(text.clone()),
            text,
            pending: Arc::new(Vec::new()),
            pending_history: None,
        }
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

    /// The authority text at the synced version, if the wire history was
    /// applicable. Returns `None` after a pinned receipt advances the version
    /// without a usable authority edit. It never substitutes the visible text.
    pub fn synced_text(&self) -> Option<&Text> {
        self.synced.as_ref()
    }

    /// The visible text, including all pending edits.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Unconfirmed updates in order, starting at the synced version. Each
    /// update is based on the result of the previous one and contains an
    /// effects list, even when empty. Sending does not remove updates. Track
    /// in-flight payloads separately because a receipt can rebase this queue.
    pub fn sendable_updates(&self) -> &[Update] {
        &self.pending
    }

    /// Retain the unconfirmed queue without copying its updates. An empty
    /// receipt retains its allocation, as does a peer receipt with no pending
    /// updates. Acknowledgement or rebase replaces it.
    pub fn sendable_update_snapshot(&self) -> Arc<Vec<Update>> {
        self.pending.clone()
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
                effects: Some(effects),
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
    /// and the pending queue unchanged. If a pinned receipt lost the confirmed
    /// text, this returns [`ReplicaError::UnknownSyncedText`]. Load a fresh
    /// authority snapshot before using checked receipts again.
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
    /// This validates the full change geometry before mapping effects.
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
    /// echo's inserted units, wire sections, or base length. Other entries
    /// are peer edits, even if the current client once used their ID. Version
    /// errors and invalid visible edit transforms still reject the batch.
    ///
    /// Wire edits track the authority text separately. If the wire history
    /// cannot be applied, [`Self::synced_text`] returns `None` for this and
    /// later revisions. Even when it is known, the confirmed text can differ
    /// from the visible text. Use [`Self::receive_updates_with_effects`] to
    /// require exact echoes and retain a verified authority text.
    /// Effects defined with [`SharedEffectType`] can read the full edit at
    /// each receipt mapping step, including the wire edits of own echoes.
    /// A later geometry check can reject the receipt after a mapper runs.
    /// Rejection does not change the replica.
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

    fn rebase_pending(
        &self,
        update: &Update,
        changes: ChangeSet,
        mapping: EffectMapping<'_>,
    ) -> Update {
        // Even a fully overwritten edit stays queued until echoed.
        let mut mapped = update.rebase(changes, mapping);
        mapped.client_id.clone_from(&self.client_id);
        mapped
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
        if matching.exact() && synced.is_none() {
            return Err(ReplicaError::UnknownSyncedText);
        }
        let mut pending = self.pending.as_slice();
        let mut remote: Option<ChangeSet> = None;
        let mut effects = Vec::new();
        let mut has_deferred_peer_effects = false;

        // Collab 6.1.1 maps incoming effects after moving the remote edit over
        // an own echo, but before composing the next peer edit.
        for update in updates {
            // The pin does not replay the authority document. Track it without
            // making it a prerequisite for the pinned receipt transform.
            if let Some(text) = &synced {
                synced = match update.changes.apply(text) {
                    Ok(text) => Some(text),
                    Err(error) if matching.exact() => return Err(error.into()),
                    Err(_) => None,
                };
            }
            let own = if let Some((next, rest)) = pending.split_first()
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
                    *remote = matching.map(remote, next.changes.desc(), true)?;
                }
                pending = rest;
                true
            } else if matching.exact() && self.local_ids.contains(&update.client_id) {
                return Err(ReplicaError::UnexpectedAcknowledgement);
            } else {
                false
            };
            if matching.exact() {
                has_deferred_peer_effects |= !own && !update.effects().is_empty();
            } else {
                matching.map_incoming(&mut effects, update, own);
            }
            if !own {
                remote = Some(match remote {
                    Some(changes) => matching.compose(changes, &update.changes)?,
                    None => update.changes.clone(),
                });
            }
        }

        let mut pending_maps = Vec::new();
        let mut rebased_pending = Vec::new();
        let has_peer_updates = remote.is_some();
        let changes = if let Some(mut remote) = remote {
            for update in pending {
                let changes = matching.map(&update.changes, remote.desc(), false)?;
                remote = matching.map(&remote, update.changes.desc(), true)?;
                if matching.exact() {
                    pending_maps.push((changes, remote.desc().clone()));
                } else {
                    rebased_pending.push(self.rebase_pending(
                        update,
                        changes,
                        EffectMapping::Full(&remote),
                    ));
                }
            }
            remote
        } else {
            ChangeSet::of(self.text.len(), [])?
        };

        // Checked receipts validate all geometry before calling any mapper.
        // Pinned receipts validate the visible edit after finishing effect maps.
        let checked_text = if matching.exact() {
            Some(changes.apply(&self.text)?)
        } else {
            None
        };
        let over_pending = if has_deferred_peer_effects && !pending_maps.is_empty() {
            let length = synced
                .as_ref()
                .ok_or(ReplicaError::UnknownSyncedText)?
                .len();
            Some(
                matching
                    .compose_pending(length, pending_maps.iter().map(|(changes, _)| changes))?,
            )
        } else if !effects.is_empty() && !rebased_pending.is_empty() {
            let length = rebased_pending[0].changes.length();
            Some(matching.compose_pending(length, rebased_pending.iter().map(Update::changes))?)
        } else {
            None
        };

        if matching.exact() {
            let mut echoes = self.pending[..self.pending.len() - pending.len()]
                .iter()
                .peekable();
            for update in updates {
                let own = echoes
                    .peek()
                    .is_some_and(|echo| echo.client_id == update.client_id);
                matching.map_incoming(&mut effects, update, own);
                if own {
                    echoes.next();
                }
            }
            rebased_pending.extend(pending.iter().zip(pending_maps).map(
                |(update, (changes, desc))| {
                    self.rebase_pending(update, changes, EffectMapping::Description(&desc))
                },
            ));
        }
        if let Some(over) = over_pending {
            effects = matching
                .effect_mapping(EffectMapping::Full(&over))
                .map_effects(&effects);
        }
        let text = match checked_text {
            Some(text) => text,
            None => changes.apply(&self.text)?,
        };
        let pending = if !rebased_pending.is_empty() {
            Arc::new(rebased_pending)
        } else if pending.len() == self.pending.len() {
            self.pending.clone()
        } else {
            Arc::new(pending.to_vec())
        };
        let pending_history = if Arc::ptr_eq(&pending, &self.pending) {
            self.pending_history.clone()
        } else {
            self.pending_history
                .as_ref()
                .map(|_| PendingHistory::base(&pending))
        };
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
