//! Route Basic Setup Search actions without operating on host controls.

use super::{Accepted, CommandHostAction, CommandKeyContext, EditorState, EditorView, publish};
use crate::utf16::{
    TransactionPlan,
    search::{
        QueryCommand, QueryCommandResult, RegExpCommandError, SearchCommandPlan, SearchPanelInput,
        StockSearchPanel, close_search_panel, get_search_panel, open_search_panel,
        search_panel_open, select_next_occurrence, select_selection_matches,
    },
    setup::BASIC_SETUP,
};
use crate::{EditError, Transaction, search::SearchAction};
use std::time::Duration;

pub(super) fn run(
    action: SearchAction,
    state: &EditorState,
    view: &mut EditorView,
    context: &CommandKeyContext<'_>,
    now: Duration,
) -> Result<Option<Accepted>, RegExpCommandError> {
    use SearchAction::*;

    if !*state.facet(&BASIC_SETUP).map_err(EditError::from)? {
        return Ok(None);
    }
    let input = context.search_panel_input;
    let was_open = search_panel_open(state);
    let (plan, host_action) = match action {
        OpenSearchPanel => {
            let plan = open_search_panel(state, input)?;
            return open(plan, was_open, input, state, view, now).map(Some);
        }
        CloseSearchPanel => (
            close_search_panel(state)?,
            (context.search_panel_has_focus || input == SearchPanelInput::Focused)
                .then_some(CommandHostAction::FocusEditor),
        ),
        GotoLine => {
            return Ok(Some(Accepted {
                host_action: Some(CommandHostAction::OpenGotoLine),
                ..Default::default()
            }));
        }
        SelectNextOccurrence => (select_next_occurrence(state)?, None),
        SelectSelectionMatches => (select_selection_matches(state)?.map(transaction), None),
        FindNext | FindPrevious | SelectMatches | ReplaceNext | ReplaceAll => {
            let command = match action {
                FindNext => QueryCommand::FindNext,
                FindPrevious => QueryCommand::FindPrevious,
                SelectMatches => QueryCommand::SelectMatches,
                ReplaceNext => QueryCommand::ReplaceNext,
                ReplaceAll => QueryCommand::ReplaceAll,
                _ => unreachable!(),
            };
            match command.run(state, input)? {
                QueryCommandResult::Unhandled => return Ok(None),
                QueryCommandResult::OpenPanel(plan) => {
                    return open(plan, was_open, input, state, view, now).map(Some);
                }
                QueryCommandResult::Update(plan) => (
                    Some(transaction(plan)),
                    (matches!(action, FindNext | FindPrevious)
                        && was_open
                        && input == SearchPanelInput::Focused)
                        .then_some(CommandHostAction::SelectSearchInput),
                ),
            }
        }
    };
    let Some(plan) = plan else { return Ok(None) };
    let update = publish(plan, state, view, now)?;
    Ok(Some(Accepted {
        update: Some(update),
        host_action: host_action.filter(|action| {
            *action != CommandHostAction::SelectSearchInput || search_panel_open(view.state())
        }),
        ..Default::default()
    }))
}

fn open(
    plan: Option<TransactionPlan>,
    was_open: bool,
    input: SearchPanelInput,
    state: &EditorState,
    view: &mut EditorView,
    now: Duration,
) -> Result<Accepted, RegExpCommandError> {
    let update = plan
        .map(|plan| publish(plan, state, view, now))
        .transpose()?;
    // Opening accepts even if the main field is already focused or absent.
    // Only the stock panel selects its field on mount. Custom panels own
    // their mount behavior.
    let host_action = if was_open {
        (input == SearchPanelInput::Unfocused && search_panel_open(view.state()))
            .then_some(CommandHostAction::FocusAndSelectSearchInput)
    } else {
        get_search_panel::<StockSearchPanel>(view)
            .is_some()
            .then_some(CommandHostAction::SelectSearchInput)
    };
    Ok(Accepted {
        update,
        host_action,
        ..Default::default()
    })
}

fn transaction(mut plan: SearchCommandPlan) -> TransactionPlan {
    plan.transaction
        .annotations
        .push(Transaction::user_event_annotation().of(plan.user_event.to_owned()));
    plan.transaction
}
