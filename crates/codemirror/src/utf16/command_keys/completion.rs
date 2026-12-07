//! Keys from the `@codemirror/autocomplete` 6.20.4 default keymap.

use std::time::Duration;

use crate::{
    EditError,
    autocomplete::{
        AutocompleteCommand,
        utf16::{
            CompletionSession, CompletionSourceSession, CompletionStatus, ViewCompletions,
            completion_active_effect, set_selected_completion,
        },
    },
    utf16::{
        EditorState, PreparedTransaction, TransactionSpec,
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
/// A pick updates the source results through those steps, not a manual close.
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
/// This listener does not check interaction delay or read-only. Ordinary
/// input after the pick remains subject to the editor's input policy.
///
/// A returned update is the pick only, not key consumption. Process it and
/// forward its steps to the source session, if any, before routing the same
/// key normally. Use the new snapshot for key routing and any ordinary input
/// that follows. A source session updates its list from the accepted steps.
/// A caller-published list closes on success, even for a filtered no-op.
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
    if ViewCompletions::get(view).is_none() {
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
    if update.is_some()
        && let CompletionCommitSession::Ready(ready) = session
    {
        ready.close();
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
    visible_rows: Option<usize>,
) -> Result<Option<Accepted>, EditError> {
    if ViewCompletions::get(view).is_none() {
        return Ok(None);
    }
    match route {
        Some(KeyRoute::Ready(context)) => run_ready(command, state, view, context, now),
        Some(KeyRoute::Sources(context)) => run_sources(command, state, view, context, now),
        None => run_installed(command, state, view, now, visible_rows),
    }
}

fn run_installed(
    command: AutocompleteCommand,
    state: &EditorState,
    view: &mut EditorView,
    now: Duration,
    visible_rows: Option<usize>,
) -> Result<Option<Accepted>, EditError> {
    use AutocompleteCommand::*;
    let Some(driver) = ViewCompletions::get(view) else {
        return Ok(None);
    };
    let effect =
        match command {
            StartCompletion => completion_active_effect(true),
            CloseCompletion if driver.session.status() != CompletionStatus::Inactive => {
                completion_active_effect(false)
            }
            NextCompletion
            | PreviousCompletion
            | NextCompletionPage
            | PreviousCompletionPage
            | AcceptCompletion => {
                let Some(ready) = driver
                    .session
                    .keyboard_ready(driver.now(), driver.interaction_delay())
                else {
                    return Ok(None);
                };
                if command == AcceptCompletion {
                    let Some(candidate) = pick_candidate(ready, state, now, None)? else {
                        return Ok(None);
                    };
                    return Ok(Some(Accepted {
                        update: Some(view.dispatch_prepared(candidate)?),
                        ..Default::default()
                    }));
                }
                let page = matches!(command, NextCompletionPage | PreviousCompletionPage)
                    .then(|| visible_rows.map_or(1, |count| count.saturating_sub(1).max(2)));
                set_selected_completion(ready.selection_after_move(
                    matches!(command, NextCompletion | NextCompletionPage),
                    page,
                ))
            }
            _ => return Ok(None),
        };
    let update = view.dispatch(&[TransactionSpec {
        effects: &[effect],
        annotations: &[command_time(now)],
        ..Default::default()
    }])?;
    Ok(Some(Accepted {
        update: Some(update),
        ..Default::default()
    }))
}

/// Apply a commit key to the installed source session before keymap dispatch.
/// The accepted step goes through the plugin like an ordinary editor update.
pub(super) fn commit_installed(
    view: &mut EditorView,
    key: &str,
    modifiers: KeyModifiers,
    platform: KeyPlatform,
    now: Duration,
) -> Result<Option<ViewUpdate>, EditError> {
    let mut units = key.encode_utf16();
    let Some(ch) = units.next() else {
        return Ok(None);
    };
    if units.next().is_some()
        || modifiers.meta
        || modifiers.control && !(platform == KeyPlatform::Windows && modifiers.alt)
    {
        return Ok(None);
    }
    let Some(ready) = ViewCompletions::get(view).and_then(|driver| driver.session.ready()) else {
        return Ok(None);
    };
    let state = view.state().clone();
    ready
        .accept_commit_character(&state, ch, &[command_time(now)])?
        .map(|candidate| view.dispatch_prepared(candidate))
        .transpose()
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
        CloseCompletion => return Ok(session.close_completion_at(now).then_some(accepted)),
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
    pick_candidate(session, state, now, commit_character)?
        .map(|candidate| view.dispatch_prepared(candidate))
        .transpose()
}

fn pick_candidate<'a>(
    session: &CompletionSession,
    state: &'a EditorState,
    now: Duration,
    commit_character: Option<u16>,
) -> Result<Option<PreparedTransaction<'a>>, EditError> {
    let annotations = [command_time(now)];
    if let Some(character) = commit_character {
        session.accept_commit_character(state, character, &annotations)
    } else {
        session.accept_selected_with_annotations(state, &annotations)
    }
}
