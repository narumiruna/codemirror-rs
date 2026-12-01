//! Text-only collaboration in UTF-16 code units, including lone surrogates.
//!
//! [`Authority`] accepts ordered text updates and keeps a versioned log.
//! [`Replica`] applies contiguous batches from a trusted authority. The host
//! assigns and authenticates distinct client IDs, carries versions and payloads,
//! and decides when to submit and deliver batches. Transport, shared effects,
//! and editor extensions are outside this module. Pass raw change JSON to the
//! lossless decoder; do not decode its inserted strings as Rust strings.
//!
//! Acceptance and receipt transforms follow `@codemirror/collab` 6.1.1, with
//! additional validation. See `docs/licenses/codemirror-collab.txt` for the
//! upstream MIT notice.

use codemirror_state::{
    EditError, SerializationError,
    utf16::{ChangeSet, Text},
};

mod authority;
pub use authority::{Authority, AuthorityError};

/// One text update in the exact UTF-16 coordinates of its base document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Update {
    client_id: String,
    changes: ChangeSet,
}

impl Update {
    pub fn new(client_id: impl Into<String>, changes: ChangeSet) -> Self {
        Self {
            client_id: client_id.into(),
            changes,
        }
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
}

impl From<EditError> for ReplicaError {
    fn from(error: EditError) -> Self {
        Self::Edit(error)
    }
}

/// One client with confirmed text and an ordered queue of optimistic edits.
#[derive(Clone, Debug)]
pub struct Replica {
    client_id: String,
    version: usize,
    synced: Text,
    text: Text,
    pending: Vec<Update>,
}

impl Replica {
    /// Start with the authority text at `start_version` and no pending edits.
    pub fn new(client_id: impl Into<String>, start_version: usize, text: Text) -> Self {
        Self {
            client_id: client_id.into(),
            version: start_version,
            synced: text.clone(),
            text,
            pending: Vec::new(),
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
        let text = changes.apply(&self.text)?;
        if !changes.is_empty() {
            self.pending
                .push(Update::new(self.client_id.clone(), changes));
        }
        self.text = text;
        Ok(())
    }

    /// Decode all `(client_id, raw changes JSON)` pairs before applying the batch.
    /// The host must validate the envelope and must not supply shared effects.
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
        if from_version != self.version {
            return Err(ReplicaError::UnexpectedVersion {
                expected: self.version,
                received: from_version,
            });
        }
        if updates.is_empty() {
            return Ok(());
        }
        let version = self
            .version
            .checked_add(updates.len())
            .ok_or(ReplicaError::VersionOverflow)?;
        let mut synced = self.synced.clone();
        let mut pending = self.pending.as_slice();
        let mut remote: Option<ChangeSet> = None;

        // Collab 6.1.1 receipt order: compose peers, and move the accumulated
        // remote edit over each acknowledged local edit before continuing.
        for update in updates {
            synced = update.changes.apply(&synced)?;
            if update.client_id == self.client_id {
                let (next, rest) = pending
                    .split_first()
                    .ok_or(ReplicaError::UnexpectedAcknowledgement)?;
                let matches = match &remote {
                    Some(remote) => next.changes.map(remote, false)? == update.changes,
                    None => next.changes == update.changes,
                };
                if !matches {
                    return Err(ReplicaError::MismatchedAcknowledgement);
                }
                if let Some(remote) = &mut remote {
                    *remote = remote.map(&next.changes, true)?;
                }
                pending = rest;
            } else {
                remote = Some(match remote {
                    Some(changes) => changes.compose(&update.changes)?,
                    None => update.changes.clone(),
                });
            }
        }

        if let Some(mut remote) = remote {
            let mut rebased = Vec::with_capacity(pending.len());
            for update in pending {
                let changes = update.changes.map(&remote, false)?;
                remote = remote.map(&update.changes, true)?;
                // Even a fully overwritten local edit stays queued until echoed.
                rebased.push(Update::new(self.client_id.clone(), changes));
            }
            self.text = remote.apply(&self.text)?;
            self.pending = rebased;
        } else {
            self.pending.drain(..self.pending.len() - pending.len());
        }
        self.synced = synced;
        self.version = version;
        Ok(())
    }
}
