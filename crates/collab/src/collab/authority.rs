use std::borrow::Cow;

use crate::{ChangeDesc, EditError};

use super::{CollabError, Update, VersionedChange, matches_echo_geometry};

/// The client and shape of one update already accepted by the authority.
#[derive(Clone, Copy, Debug)]
pub struct UpdateDescription<'a> {
    pub client_id: &'a str,
    pub changes: &'a ChangeDesc,
}

/// An accepted update in an authority history. Use [`Self::Full`] when the
/// inserted text is available, so acknowledgement can check it as well.
#[derive(Clone, Copy, Debug)]
pub enum AuthorityUpdate<'a> {
    Full(&'a Update),
    Description(UpdateDescription<'a>),
}

impl<'a> AuthorityUpdate<'a> {
    fn description(self) -> UpdateDescription<'a> {
        match self {
            Self::Full(update) => UpdateDescription {
                client_id: update.client_id(),
                changes: update.change_desc(),
            },
            Self::Description(description) => description,
        }
    }

    fn matches_echo(
        self,
        expected: &VersionedChange,
        through: Option<&ChangeDesc>,
    ) -> Result<bool, EditError> {
        let through = through.filter(|desc| !desc.is_empty());
        Ok(match self {
            Self::Full(update) => {
                let expected = match through {
                    Some(desc) => Cow::Owned(expected.map(desc, false)?),
                    None => Cow::Borrowed(expected),
                };
                expected.matches_echo(&update.edit)
            }
            Self::Description(update) => {
                let expected = match through {
                    Some(desc) => Cow::Owned(expected.desc.map(desc, false)?),
                    None => Cow::Borrowed(&expected.desc),
                };
                matches_echo_geometry(&expected, update.changes)
            }
        })
    }
}

/// Rebase submitted updates over a history of full updates.
/// See [`rebase_updates_mixed`] for the base version and batch requirements.
pub fn rebase_updates(updates: &[Update], over: &[Update]) -> Result<Vec<Update>, CollabError> {
    rebase(updates, over.iter().map(AuthorityUpdate::Full))
}

/// Rebase submitted updates over a history of change descriptions.
/// Acknowledgements can check geometry but not inserted text.
pub fn rebase_updates_described(
    updates: &[Update],
    over: &[UpdateDescription<'_>],
) -> Result<Vec<Update>, CollabError> {
    rebase(
        updates,
        over.iter().copied().map(AuthorityUpdate::Description),
    )
}

/// Rebase submitted updates over the accepted suffix since their base version.
/// The history can mix full updates and change descriptions in authority order.
/// Both lists must start at the same document and use consecutive coordinates.
///
/// Drop accepted submissions from the start of the queue. A full echo must
/// match edit geometry, inserted bytes, and logical LF boundaries on the wire.
/// A description checks geometry only.
/// Splits in unchanged spans and in insertions at the same position are permitted.
/// A mapped update loses its origin; an unmapped suffix keeps its origins.
///
/// Which wire boundaries survive can depend on which entries are descriptions.
/// Like upstream, combining two nonempty peer edits leaves only a description
/// for subsequent transforms. Call once per batch if the client received the
/// suffix in separate batches, and pass each result to the next call.
///
/// The function has no base text. Use [`Update::apply_to`] to validate the
/// returned edits against the current authority text before accepting them.
pub fn rebase_updates_mixed(
    updates: &[Update],
    over: &[AuthorityUpdate<'_>],
) -> Result<Vec<Update>, CollabError> {
    rebase(updates, over.iter().copied())
}

fn rebase<'a>(
    mut pending: &[Update],
    over: impl Iterator<Item = AuthorityUpdate<'a>> + Clone,
) -> Result<Vec<Update>, CollabError> {
    let Some(first) = pending
        .first()
        .map(Update::change_desc)
        .or_else(|| over.clone().next().map(|entry| entry.description().changes))
    else {
        return Ok(Vec::new());
    };
    let length = first.length();
    check_chain(pending.iter().map(Update::change_desc), length)?;
    check_chain(
        over.clone().map(|entry| entry.description().changes),
        length,
    )?;
    if pending.is_empty() {
        return Ok(Vec::new());
    }

    let mut remote: Option<RemoteChanges> = None;
    for update in over {
        let description = update.description();
        if let Some((next, rest)) = pending.split_first()
            && next.client_id() == description.client_id
        {
            if !update.matches_echo(&next.edit, remote.as_ref().map(RemoteChanges::desc))? {
                return Err(CollabError::MismatchedAcknowledgement);
            }
            if let Some(through) = remote.as_mut() {
                through.map_over(next.change_desc())?;
            }
            pending = rest;
        } else {
            remote = Some(match remote {
                Some(previous) => previous.compose(update)?,
                None => RemoteChanges::from(update),
            });
        }
    }
    let Some(mut remote) = remote else {
        return Ok(pending.to_vec());
    };
    pending
        .iter()
        .map(|update| {
            let edit = update.edit.map(remote.desc(), false)?;
            remote.map_over(update.change_desc())?;
            Ok(update.with_mapped_edit(edit, remote.desc(), false))
        })
        .collect()
}

fn check_chain<'a>(
    descriptions: impl Iterator<Item = &'a ChangeDesc>,
    mut length: usize,
) -> Result<(), EditError> {
    for desc in descriptions {
        if desc.length() != length {
            return Err(EditError::MismatchedLength);
        }
        length = desc.new_length();
    }
    Ok(())
}

// The accumulator emulates ChangeDesc.composeDesc and the two mapDesc
// implementations. ChangeSet.mapDesc normalizes sections even over an identity.
enum RemoteChanges {
    Full(VersionedChange),
    Description(ChangeDesc),
}

impl From<AuthorityUpdate<'_>> for RemoteChanges {
    fn from(update: AuthorityUpdate<'_>) -> Self {
        match update {
            AuthorityUpdate::Full(update) => Self::Full(update.edit.clone()),
            AuthorityUpdate::Description(update) => Self::Description(update.changes.clone()),
        }
    }
}

impl RemoteChanges {
    fn desc(&self) -> &ChangeDesc {
        match self {
            Self::Full(edit) => &edit.desc,
            Self::Description(desc) => desc,
        }
    }

    fn compose(self, next: AuthorityUpdate<'_>) -> Result<Self, EditError> {
        let next_desc = next.description().changes;
        if self.desc().is_empty() {
            Ok(Self::from(next))
        } else if next_desc.is_empty() {
            Ok(self)
        } else {
            Ok(Self::Description(self.desc().compose(next_desc)?))
        }
    }

    fn map_over(&mut self, local: &ChangeDesc) -> Result<(), EditError> {
        match self {
            Self::Full(edit) => {
                *edit =
                    VersionedChange::new(edit.changes.map_desc(local, true)?, local.new_length())?;
            }
            Self::Description(desc) => *desc = desc.map(local, true)?,
        }
        Ok(())
    }
}
