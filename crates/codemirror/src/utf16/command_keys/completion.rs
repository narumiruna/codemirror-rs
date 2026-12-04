//! Keys from the `@codemirror/autocomplete` 6.20.4 default keymap.

use std::time::Duration;

use crate::{
    EditError,
    autocomplete::{
        AutocompleteCommand,
        utf16::{CompletionAction, CompletionSession, CompletionSourceSession},
    },
    utf16::{
        EditorState,
        language::IndentContext,
        setup::BASIC_SETUP,
        view::{
            EditorView, ViewUpdate,
            keymap::{KeyModifiers, KeyPlatform},
        },
    },
};

use super::{Accepted, CommandHostAction, command_time};

/// Completion input for one key. The host owns source execution, refresh,
/// and list rendering. Only a ready list for the exact view snapshot can
/// handle movement, Enter, or Escape. Home and End are not completion keys.
///
/// Movement and Escape change the session without a view transaction. A
/// pick dispatches a checked transaction and closes the list after success,
/// even if a filter canceled the edit. Publish again to use the new snapshot.
pub struct CompletionKeyContext<'a> {
    /// Pass even an empty session to enable requests for explicit starts.
    pub session: &'a mut CompletionSession,
    /// When the current list first opened, from the dispatch clock. Keep this
    /// time on ready refreshes of the same list. Movement and Enter decline
    /// for the first 75 ms. Start and Escape do not wait.
    pub opened_at: Duration,
    /// The floor of the list height divided by its first row height. Use
    /// `None` for an unmounted list: Page keys step once but still clamp.
    pub visible_rows: Option<usize>,
}

/// Route completion keys to a caller-driven source session. Forward all
/// accepted view steps to the session and poll its deadlines on the same clock.
pub struct SourceCompletionKeyContext<'a> {
    pub session: &'a mut CompletionSourceSession,
    /// When the current list first opened. Keep this time on ready refreshes.
    pub opened_at: Duration,
    /// Whole first-row heights in the list, or `None` if it is not mounted.
    pub visible_rows: Option<usize>,
}

/// The current completion list or its source driver for a commit-key pick.
pub enum CompletionCommitSession<'a> {
    Ready(&'a mut CompletionSession),
    Sources(&'a mut CompletionSourceSession),
}

/// Apply a Basic Setup commit-key pick before routing an editor key down.
/// Pass the raw key name in UTF-16, not a normalized binding name or input text.
/// Only one exact unit matches. Meta and Control decline, except Windows
/// Control+Alt without Meta. The selected row must be current and enabled.
/// This does not wait for the completion interaction delay. Like other native
/// picks, it does not edit a read-only state.
///
/// A returned update is the pick only, not key consumption. Process it and
/// forward its steps to the source session, if any, before routing the same
/// key normally. Use the new snapshot for key routing and any ordinary input
/// that follows. On success the list closes, even for a filtered no-op.
/// The key dispatcher does not call this step on its own.
pub fn commit_completion_character(
    view: &mut EditorView,
    session: CompletionCommitSession<'_>,
    key: &[u16],
    modifiers: KeyModifiers,
    platform: KeyPlatform,
    now: Duration,
) -> Result<Option<ViewUpdate>, EditError> {
    let [character] = *key else {
        return Ok(None);
    };
    if modifiers.meta || modifiers.control && !(platform == KeyPlatform::Windows && modifiers.alt) {
        return Ok(None);
    }
    let state = view.state().clone();
    if !*state.facet(&BASIC_SETUP)? {
        return Ok(None);
    }
    let ready = match &session {
        CompletionCommitSession::Ready(ready) => &**ready,
        CompletionCommitSession::Sources(sources) => {
            let Some(ready) = sources.ready() else {
                return Ok(None);
            };
            ready
        }
    };
    let update = pick(ready, &state, view, now, Some(character))?;
    if update.is_some() {
        match session {
            CompletionCommitSession::Ready(ready) => {
                ready.close();
            }
            CompletionCommitSession::Sources(sources) => {
                sources.close_completion();
            }
        }
    }
    Ok(update)
}

pub(super) enum KeyRoute<'borrow, 'context> {
    Ready(&'borrow mut CompletionKeyContext<'context>),
    Sources(&'borrow mut SourceCompletionKeyContext<'context>),
}

pub(super) fn run(
    command: AutocompleteCommand,
    state: &EditorState,
    view: &mut EditorView,
    route: Option<KeyRoute<'_, '_>>,
    now: Duration,
) -> Result<Option<Accepted>, EditError> {
    let Some(route) = route else {
        return Ok(None);
    };
    if !*state.facet(&BASIC_SETUP)? {
        return Ok(None);
    }
    match route {
        KeyRoute::Ready(context) => run_ready(command, state, view, context, now),
        KeyRoute::Sources(context) => run_sources(command, state, view, context, now),
    }
}

fn run_ready(
    command: AutocompleteCommand,
    state: &EditorState,
    view: &mut EditorView,
    context: &mut CompletionKeyContext<'_>,
    now: Duration,
) -> Result<Option<Accepted>, EditError> {
    use AutocompleteCommand::*;
    let mut accepted = Accepted::default();
    if command == StartCompletion {
        accepted.host_action = Some(CommandHostAction::StartCompletion);
        return Ok(Some(accepted));
    }
    let session = &mut *context.session;
    if !session.is_open_for(state) {
        return Ok(None);
    }
    if command == CloseCompletion {
        session.close();
        return Ok(Some(accepted));
    }
    if !interactive(context.opened_at, now) {
        return Ok(None);
    }
    match command {
        NextCompletion | PreviousCompletion => {
            session.move_selection(command == NextCompletion);
        }
        NextCompletionPage | PreviousCompletionPage => {
            session.move_selection_page(command == NextCompletionPage, context.visible_rows);
        }
        AcceptCompletion => {
            let Some(update) = pick(session, state, view, now, None)? else {
                return Ok(None);
            };
            accepted.update = Some(update);
            session.close();
        }
        _ => return Ok(None),
    }
    Ok(Some(accepted))
}

fn run_sources(
    command: AutocompleteCommand,
    state: &EditorState,
    view: &mut EditorView,
    context: &mut SourceCompletionKeyContext<'_>,
    now: Duration,
) -> Result<Option<Accepted>, EditError> {
    use AutocompleteCommand::*;
    let session = &mut *context.session;
    if !session.is_current(state) {
        return Ok(None);
    }
    let mut accepted = Accepted::default();
    match command {
        StartCompletion => {
            session.start_completion(now);
        }
        CloseCompletion => return Ok(session.close_completion().then_some(accepted)),
        _ if !interactive(context.opened_at, now) => return Ok(None),
        NextCompletion | PreviousCompletion => {
            return Ok(session
                .move_selection(command == NextCompletion)
                .then_some(accepted));
        }
        NextCompletionPage | PreviousCompletionPage => {
            return Ok(session
                .move_selection_page(command == NextCompletionPage, context.visible_rows)
                .then_some(accepted));
        }
        AcceptCompletion => {
            let Some(ready) = session.ready() else {
                return Ok(None);
            };
            let Some(update) = pick(ready, state, view, now, None)? else {
                return Ok(None);
            };
            accepted.update = Some(update);
            session.close_completion();
        }
        _ => return Ok(None),
    }
    Ok(Some(accepted))
}

fn interactive(opened_at: Duration, now: Duration) -> bool {
    now.saturating_sub(opened_at) >= Duration::from_millis(75)
}

fn pick(
    session: &CompletionSession,
    state: &EditorState,
    view: &mut EditorView,
    now: Duration,
    commit_character: Option<u16>,
) -> Result<Option<ViewUpdate>, EditError> {
    let Some(selected) = session.selected_index() else {
        return Ok(None);
    };
    let row = &session.rows()[selected];
    if commit_character.is_some_and(|character| {
        !row.commit_characters
            .iter()
            .any(|key| key.as_slice() == [character])
    }) {
        return Ok(None);
    }
    session
        .accept_with_action(state, row, &[command_time(now)], |row| {
            let Some(snippet) = &row.item.snippet else {
                return Ok(CompletionAction::Text);
            };
            let indent = IndentContext::new(state, Default::default())?;
            Ok(CompletionAction::Snippet {
                snippet: (**snippet).clone(),
                indent_unit: indent.indent_string(indent.unit()),
            })
        })?
        .map(|candidate| view.dispatch_prepared(candidate))
        .transpose()
}
