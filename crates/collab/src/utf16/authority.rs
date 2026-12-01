use codemirror_state::{
    EditError, SerializationError,
    utf16::{ChangeDesc, ChangeSet, Text},
};

use super::Update;

/// A rejected authority operation. Rejection does not change the text or log.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthorityError {
    Edit(EditError),
    Json(SerializationError),
    UnexpectedVersion {
        oldest: usize,
        current: usize,
        received: usize,
    },
    VersionOverflow,
    MixedClientIds,
    MismatchedAcknowledgement,
}

impl From<EditError> for AuthorityError {
    fn from(error: EditError) -> Self {
        Self::Edit(error)
    }
}

/// An in-memory authority for a text-only UTF-16 collaboration session.
/// The full log is retained from the starting version.
#[derive(Clone, Debug)]
pub struct Authority {
    start_version: usize,
    text: Text,
    log: Vec<Update>,
}

impl Authority {
    /// Start with `text` at `start_version` and no accepted updates beyond it.
    pub fn new(start_version: usize, text: Text) -> Self {
        Self {
            start_version,
            text,
            log: Vec::new(),
        }
    }

    pub fn version(&self) -> usize {
        self.start_version + self.log.len()
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Return the full contiguous suffix for `Replica::receive_updates`,
    /// starting at `from_version`. The current version has an empty suffix.
    pub fn updates_since(&self, from_version: usize) -> Result<&[Update], AuthorityError> {
        from_version
            .checked_sub(self.start_version)
            .and_then(|offset| self.log.get(offset..))
            .ok_or_else(|| AuthorityError::UnexpectedVersion {
                oldest: self.start_version,
                current: self.version(),
                received: from_version,
            })
    }

    /// Decode `(client_id, raw changes JSON)` pairs and accept them atomically.
    /// The host checks the envelope and authenticates the client ID. Do not
    /// submit shared effects or decode inserted text as Rust strings.
    pub fn accept_updates_json(
        &mut self,
        base_version: usize,
        updates: &[(&str, &str)],
    ) -> Result<(usize, &[Update]), AuthorityError> {
        let updates = updates
            .iter()
            .map(|&(id, json)| Update::from_changes_json(id, json))
            .collect::<Result<Vec<_>, _>>()
            .map_err(AuthorityError::Json)?;
        self.accept_updates(base_version, &updates)
    }

    /// Accept one client's ordered queue or a prefix of it at `base_version`.
    /// Each update uses the result of the previous one as its base. On a stale
    /// submission, rebase over the accepted suffix and drop matching own
    /// echoes from the front of the queue. Unlike upstream's ID-only check,
    /// an echo must also match the mapped sections, inserted units, and stored
    /// line breaks exactly. Retry the original queue at its original version.
    ///
    /// Return `(from_version, newly_accepted)` with the version immediately
    /// before the append. An empty or fully acknowledged submission appends
    /// nothing. An accepted identity edit still advances the version.
    /// Replicas behind `from_version` need earlier log entries, too.
    ///
    /// The pin rebases over the suffix as one batch. Different receipt batch
    /// boundaries can produce different results, and even with one batch the
    /// pin uses different authority and receipt transforms for some identity
    /// edits. Exact echo checks reject incompatible histories rather than
    /// acknowledging different edits. If necessary, have the client pull and
    /// resubmit at the current version instead of accepting a stale submission.
    pub fn accept_updates(
        &mut self,
        base_version: usize,
        updates: &[Update],
    ) -> Result<(usize, &[Update]), AuthorityError> {
        let over = self.updates_since(base_version)?;
        let mut length = over.first().map_or(self.text.len(), |u| u.changes.length());
        if let Some(first) = updates.first() {
            for update in updates {
                if update.client_id != first.client_id {
                    return Err(AuthorityError::MixedClientIds);
                }
                if update.changes.length() != length {
                    return Err(EditError::MismatchedLength.into());
                }
                length = update.changes.new_length();
            }
        }

        let accepted = rebase_updates(updates, over)?;
        let from_version = self.version();
        from_version
            .checked_add(accepted.len())
            .ok_or(AuthorityError::VersionOverflow)?;
        let mut text = self.text.clone();
        for update in &accepted {
            text = update.changes.apply(&text)?;
        }
        let offset = self.log.len();
        self.log.extend(accepted);
        self.text = text;
        Ok((from_version, &self.log[offset..]))
    }
}

// Collab 6.1.1 rebaseUpdates: accumulate peers, advance past the queue head
// for each own echo, then map the rest of the queue in order.
fn rebase_updates(mut pending: &[Update], over: &[Update]) -> Result<Vec<Update>, AuthorityError> {
    let mut remote: Option<RemoteChanges> = None;
    for update in over {
        let Some((next, rest)) = pending.split_first() else {
            return Ok(Vec::new());
        };
        if update.client_id == next.client_id {
            check_acknowledgement(next, update, remote.as_ref())?;
            if let Some(remote) = &mut remote {
                remote.map_over(&next.changes)?;
            }
            pending = rest;
        } else {
            remote = Some(match remote {
                Some(remote) => remote.compose(&update.changes)?,
                None => RemoteChanges::Full(update.changes.clone()),
            });
        }
    }
    let Some(mut remote) = remote else {
        return Ok(pending.to_vec());
    };
    pending
        .iter()
        .map(|update| {
            let changes = remote.map_submitted(&update.changes)?;
            remote.map_over(&update.changes)?;
            Ok(Update::new(update.client_id.clone(), changes))
        })
        .collect()
}

// Rust validation, not part of upstream's ID-only acknowledgement rule.
fn check_acknowledgement(
    submitted: &Update,
    accepted: &Update,
    remote: Option<&RemoteChanges>,
) -> Result<(), AuthorityError> {
    let matches = match remote {
        Some(remote) => remote.map_submitted(&submitted.changes)? == accepted.changes,
        None => submitted.changes == accepted.changes,
    };
    if matches {
        Ok(())
    } else {
        Err(AuthorityError::MismatchedAcknowledgement)
    }
}

// In the pin, composeDesc returns a description unless it takes an identity
// shortcut. mapDesc on a full set, unlike on a description, always maps.
enum RemoteChanges {
    Full(ChangeSet),
    Description(ChangeDesc),
}

impl RemoteChanges {
    fn desc(&self) -> &ChangeDesc {
        match self {
            Self::Full(changes) => changes.desc(),
            Self::Description(desc) => desc,
        }
    }

    fn compose(self, next: &ChangeSet) -> Result<Self, EditError> {
        if self.desc().is_empty() {
            Ok(Self::Full(next.clone()))
        } else if next.is_empty() {
            Ok(self)
        } else {
            Ok(Self::Description(self.desc().compose(next.desc())?))
        }
    }

    fn map_submitted(&self, local: &ChangeSet) -> Result<ChangeSet, EditError> {
        local.map_desc(self.desc(), false)
    }

    fn map_over(&mut self, local: &ChangeSet) -> Result<(), EditError> {
        match self {
            Self::Full(changes) => *changes = changes.map_sections(local.desc(), true)?,
            Self::Description(desc) => *desc = desc.map(local.desc(), true)?,
        }
        Ok(())
    }
}
