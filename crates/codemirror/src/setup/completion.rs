//! Preset commit-character handling from `@codemirror/autocomplete` 6.20.4.
//! See `docs/licenses/codemirror-autocomplete.txt`.

use std::{sync::LazyLock, time::Duration};

use crate::{
    EditError, Extension, Facet,
    autocomplete::session::CompletionSession,
    view::keymap::{KeyEvent, KeyPlatform},
};

use super::{EditorView, milliseconds};

static COMMIT_CHARACTERS: LazyLock<Facet<(), bool>> =
    LazyLock::new(|| Facet::new(|inputs: &[&()]| !inputs.is_empty()));

pub(super) fn commit_characters() -> Extension {
    COMMIT_CHARACTERS.of(())
}

pub(super) fn commit_key<M: Clone>(
    view: &mut EditorView<M>,
    session: &mut CompletionSession,
    event: KeyEvent<'_>,
    platform: KeyPlatform,
    now: Duration,
    metadata: &M,
) -> Result<Option<M>, EditError> {
    let modifiers = event.modifiers;
    if modifiers.meta || modifiers.control && !(platform == KeyPlatform::Windows && modifiers.alt) {
        return Ok(None);
    }
    let mut chars = event.name.chars();
    let Some(character) = chars.next().filter(|c| c.len_utf16() == 1) else {
        return Ok(None);
    };
    let state = view.state();
    if chars.next().is_some()
        || state.read_only() != session.state().read_only()
        || !*state.context().facet(&COMMIT_CHARACTERS)?
        || session.state().text() != state.text()
        || !session.state().selection().eq_with_assoc(state.selection())
    {
        return Ok(None);
    }
    let Some(id) = session.selected() else {
        return Ok(None);
    };
    let Some(proposal) = session.commit(id, character)? else {
        return Ok(None);
    };

    // The pinned keydown handler applies the pick before the key's ordinary
    // handling. Insertion of the character is a separate input operation.
    let proposal = proposal.with_time(milliseconds(now));
    let mut resolved = None;
    let metadata = view.update_checked(
        proposal.clone(),
        metadata.clone(),
        |transaction| {
            resolved = Some(transaction.clone());
            Ok(())
        },
        |_| (None, metadata.clone()),
    )?;
    // Report only accepted edits to the session. A session failure must not
    // report the already applied view edit as rejected.
    if session
        .update_after_apply(view.state(), &proposal, &resolved.unwrap(), now)
        .is_err()
    {
        session.close();
    }
    Ok(Some(metadata))
}
