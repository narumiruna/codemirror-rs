use std::{borrow::Cow, convert::identity};

use codemirror_state::{
    EditError, SerializationError,
    utf16::{ChangeDesc, ChangeSet, Text},
};

use super::{ClientId, EchoMatching, Update, effects::MappingChanges};

/// A Rust string client ID and the exact change geometry of an accepted update.
/// For arbitrary UTF-16 IDs, use [`AuthorityUpdate::DescriptionWithClientId`].
#[derive(Clone, Copy, Debug)]
pub struct UpdateDescription<'a> {
    pub client_id: &'a str,
    pub changes: &'a ChangeDesc,
}

/// An accepted history entry. Full entries let an own echo check the inserted
/// units and line boundaries as well as its geometry.
#[derive(Clone, Copy, Debug)]
pub enum AuthorityUpdate<'a> {
    Full(&'a Update),
    Description(UpdateDescription<'a>),
    /// Exact client ID and change geometry without inserted text.
    DescriptionWithClientId {
        client_id: &'a ClientId,
        changes: &'a ChangeDesc,
    },
}

impl<'a> AuthorityUpdate<'a> {
    fn changes(self) -> &'a ChangeDesc {
        match self {
            Self::Full(update) => update.changes().desc(),
            Self::Description(update) => update.changes,
            Self::DescriptionWithClientId { changes, .. } => changes,
        }
    }

    fn is_from(self, id: &ClientId) -> bool {
        match self {
            Self::Full(update) => update.client_id_lossless() == id,
            Self::Description(update) => id.as_str() == Some(update.client_id),
            Self::DescriptionWithClientId { client_id, .. } => client_id == id,
        }
    }

    fn matches(self, expected: &ChangeSet) -> bool {
        match self {
            Self::Full(update) => expected == update.changes(),
            _ => expected.desc() == self.changes(),
        }
    }
}

/// Rebase a queue over full accepted updates, validating own echoes exactly.
pub fn rebase_updates(updates: &[Update], over: &[Update]) -> Result<Vec<Update>, AuthorityError> {
    rebase_checked(updates, over.iter().map(AuthorityUpdate::Full))
}

/// Rebase a queue over accepted change descriptions without inserted text.
pub fn rebase_updates_described(
    updates: &[Update],
    over: &[UpdateDescription<'_>],
) -> Result<Vec<Update>, AuthorityError> {
    rebase_checked(
        updates,
        over.iter().copied().map(AuthorityUpdate::Description),
    )
}

/// Rebase a client's queue over one consecutive suffix of authority history.
/// Both lists start in the same document. Drop matching own echoes and map
/// remaining changes and effects over concurrent entries. Descriptions check
/// only echo geometry. Mapped updates omit their local origin plans.
/// All change transforms must succeed before effect mappers run.
///
/// This operation cannot validate inserted text against an authority document.
/// Use [`Authority::accept_updates`] when the full log and document are available.
pub fn rebase_updates_mixed(
    updates: &[Update],
    over: &[AuthorityUpdate<'_>],
) -> Result<Vec<Update>, AuthorityError> {
    rebase_checked(updates, over.iter().copied())
}

/// Rebase over full, described, or mixed history using Collab 6.1.1's
/// queue-head ID matching. A matching ID retires that submitted update
/// without reading its changes. Mapped updates drop origins; an unchanged
/// suffix retains them. The changes used in a map or composition still need
/// compatible geometry. [`super::SharedEffectType`] mappers can read inserted
/// text when the mapping remains a full set. A later change transform can
/// fail after an earlier update's effect mappers run. For checked history use
/// [`rebase_updates_mixed`].
pub fn rebase_pinned_updates(
    updates: &[Update],
    over: &[AuthorityUpdate<'_>],
) -> Result<Vec<Update>, AuthorityError> {
    rebase_pinned_updates_borrowed(updates, over).map(Cow::into_owned)
}

/// Rebase with the same rules as [`rebase_pinned_updates`]. Return the original
/// slice when either input is empty, or a borrowed suffix when history consists
/// only of own echoes. This keeps the identity of retained updates. A map over
/// peers returns owned updates.
pub fn rebase_pinned_updates_borrowed<'a>(
    updates: &'a [Update],
    over: &[AuthorityUpdate<'_>],
) -> Result<Cow<'a, [Update]>, AuthorityError> {
    if updates.is_empty() || over.is_empty() {
        return Ok(Cow::Borrowed(updates));
    }
    let result = rebase(
        updates,
        over.iter().copied(),
        EchoMatching::QueueHeadId,
        |update| update.finish(true),
    )?;
    Ok(match result {
        RebasedBatch::Retained(suffix) => Cow::Borrowed(suffix),
        RebasedBatch::Mapped(updates) => Cow::Owned(updates),
    })
}

fn rebase_checked<'a>(
    updates: &[Update],
    over: impl Iterator<Item = AuthorityUpdate<'a>> + Clone,
) -> Result<Vec<Update>, AuthorityError> {
    Ok(rebase(updates, over, EchoMatching::Exact, identity)?
        .materialize(RebasedUpdate::unchanged)
        .into_iter()
        .map(|update| update.finish(true))
        .collect())
}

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

/// An in-memory authority for a lossless UTF-16 collaboration session.
/// The full log is retained from the starting version, including typed effects.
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
    /// The host checks the envelope and authenticates the client ID. To pass
    /// typed shared effects, use [`Self::accept_updates`] with decoded updates.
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

        let accepted = rebase(
            updates,
            over.iter().map(AuthorityUpdate::Full),
            EchoMatching::Exact,
            identity,
        )?
        .materialize(RebasedUpdate::unchanged);
        let from_version = self.version();
        from_version
            .checked_add(accepted.len())
            .ok_or(AuthorityError::VersionOverflow)?;
        let mut text = self.text.clone();
        for update in &accepted {
            text = update.changes().apply(&text)?;
        }
        // Validate every edit and echo before applying any effect mapper.
        let accepted: Vec<_> = accepted
            .into_iter()
            .map(|update| update.finish(false))
            .collect();
        let offset = self.log.len();
        self.log.extend(accepted);
        self.text = text;
        Ok((from_version, &self.log[offset..]))
    }
}

enum RebasedBatch<'a, T> {
    Retained(&'a [Update]),
    Mapped(Vec<T>),
}

impl<'a, T> RebasedBatch<'a, T> {
    fn materialize(self, copy: impl FnMut(&'a Update) -> T) -> Vec<T> {
        match self {
            Self::Retained(updates) => updates.iter().map(copy).collect(),
            Self::Mapped(updates) => updates,
        }
    }
}

struct RebasedUpdate<'a> {
    source: &'a Update,
    mapping: Option<(ChangeSet, MappingChanges)>,
}

impl<'a> RebasedUpdate<'a> {
    fn unchanged(source: &'a Update) -> Self {
        Self {
            source,
            mapping: None,
        }
    }

    fn changes(&self) -> &ChangeSet {
        self.mapping
            .as_ref()
            .map_or(self.source.changes(), |(changes, _)| changes)
    }

    fn finish(self, keep_unmapped_origin: bool) -> Update {
        match self.mapping {
            Some((changes, mapping)) => {
                let mut update = self.source.rebase(changes, mapping.as_mapping());
                update.origin = None;
                update
            }
            None => {
                let mut update = self.source.clone();
                if !keep_unmapped_origin {
                    update.origin = None;
                }
                update
            }
        }
    }
}

// Collab 6.1.1 rebaseUpdates: accumulate peers, advance past the queue head
// for each own echo, then map the rest of the queue in order. Emit each update
// so pinned callers can map effects inline and checked callers can defer them.
fn rebase<'a, 'b, T>(
    mut pending: &'a [Update],
    over: impl Iterator<Item = AuthorityUpdate<'b>> + Clone,
    matching: EchoMatching,
    mut emit: impl FnMut(RebasedUpdate<'a>) -> T,
) -> Result<RebasedBatch<'a, T>, AuthorityError> {
    if matching.exact() {
        let first = pending
            .first()
            .map(|update| update.changes().desc())
            .or_else(|| over.clone().next().map(AuthorityUpdate::changes));
        let Some(first) = first else {
            return Ok(RebasedBatch::Retained(pending));
        };
        check_chain(
            first.length(),
            pending.iter().map(|update| update.changes().desc()),
        )?;
        check_chain(first.length(), over.clone().map(AuthorityUpdate::changes))?;
    }
    let mut remote: Option<MappingChanges> = None;
    for update in over {
        if pending.is_empty() && matching.exact() {
            return Ok(RebasedBatch::Retained(pending));
        }
        if let Some((next, rest)) = pending.split_first()
            && update.is_from(next.client_id_lossless())
        {
            if matching.exact() {
                let matches = match &remote {
                    Some(remote) => {
                        update.matches(&remote.map_submitted(next.changes(), matching)?)
                    }
                    None => update.matches(next.changes()),
                };
                if !matches {
                    return Err(AuthorityError::MismatchedAcknowledgement);
                }
            }
            if let Some(remote) = &mut remote {
                remote.map_over(next.changes(), matching)?;
            }
            pending = rest;
        } else {
            remote = Some(match remote {
                Some(remote) => remote.compose(update)?,
                None => MappingChanges::from(update),
            });
        }
    }
    let Some(mut remote) = remote else {
        return Ok(RebasedBatch::Retained(pending));
    };
    pending
        .iter()
        .map(|update| {
            let changes = remote.map_submitted(&update.changes, matching)?;
            remote.map_over(&update.changes, matching)?;
            let mapping = matching.effect_mapping(remote.as_mapping());
            Ok(emit(RebasedUpdate {
                source: update,
                mapping: Some((changes, mapping.snapshot())),
            }))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(RebasedBatch::Mapped)
}

fn check_chain<'a>(
    mut length: usize,
    descriptions: impl Iterator<Item = &'a ChangeDesc>,
) -> Result<(), EditError> {
    for desc in descriptions {
        if desc.length() != length {
            return Err(EditError::MismatchedLength);
        }
        length = desc.new_length();
    }
    Ok(())
}

impl From<AuthorityUpdate<'_>> for MappingChanges {
    fn from(update: AuthorityUpdate<'_>) -> Self {
        match update {
            AuthorityUpdate::Full(update) => Self::Full(update.changes.clone()),
            _ => Self::Description(update.changes().clone()),
        }
    }
}

// In the pin, composeDesc returns a description unless it takes an identity
// shortcut. mapDesc on a full set, unlike on a description, always maps.
impl MappingChanges {
    fn compose(self, next: AuthorityUpdate<'_>) -> Result<Self, EditError> {
        let desc = next.changes();
        let current = self.as_mapping().desc();
        if current.is_empty() {
            Ok(Self::from(next))
        } else if desc.is_empty() {
            Ok(self)
        } else {
            Ok(Self::Description(current.compose(desc)?))
        }
    }

    fn map_submitted(
        &self,
        local: &ChangeSet,
        matching: EchoMatching,
    ) -> Result<ChangeSet, EditError> {
        matching.map(local, self.as_mapping().desc(), false)
    }

    fn map_over(&mut self, local: &ChangeSet, matching: EchoMatching) -> Result<(), EditError> {
        match self {
            Self::Full(changes) => *changes = changes.map_sections(local.desc(), true)?,
            Self::Description(_) if !matching.exact() && local.is_empty() => {}
            Self::Description(desc) => *desc = desc.map(local.desc(), true)?,
        }
        Ok(())
    }
}
