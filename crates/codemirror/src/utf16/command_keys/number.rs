//! Installed Commands bindings for hosts that retain Number coordinates.
use super::*;
use crate::{
    TransactionCoordinates,
    utf16::{
        numeric,
        view::numeric::{EditorView as NumberView, ViewUpdate as NumberUpdate},
    },
};

#[derive(Debug, Default)]
pub struct NumberCommandKeyResult {
    pub key: KeyResult,
    pub command: Option<CommandId>,
    pub update: Option<NumberUpdate>,
}

impl CommandKeyDispatcher {
    /// Run installed Commands bindings in the Number host. Setup UI actions
    /// are not Commands. Layout operations check the addressed head, not the saved anchor.
    pub fn dispatch_number(
        &mut self,
        view: &mut NumberView,
        scope: &str,
        event: KeyEvent<'_>,
        now: Duration,
        mut geometry: CommandGeometry<'_>,
    ) -> Result<NumberCommandKeyResult, CommandKeyError> {
        let mut result = NumberCommandKeyResult::default();
        if scope == "editor" && self.tab_focus.bypass_key_bindings(event, now) {
            return Ok(result);
        }
        let start = view.state().clone();
        let mut failure = None;
        result.key = self
            .keys
            .dispatch_number(&start, scope, event, now, |id| {
                let RoutedCommand::Installed(SetupCommand::Editor(id)) = *id else {
                    return false;
                };
                match run_number(id, &start, view, &mut self.tab_focus, &mut geometry, now) {
                    Ok(None) => false,
                    Ok(Some(update)) => {
                        result.command = Some(id);
                        result.update = update;
                        true
                    }
                    Err(error) => {
                        failure = Some(CommandKeyError::Command { id, error });
                        true
                    }
                }
            })
            .map_err(CommandKeyError::Keymap)?;
        failure.map_or(Ok(result), Err)
    }
}

fn signed_plan(
    id: CommandId,
    state: &numeric::EditorState,
    g: &mut CommandGeometry<'_>,
) -> Result<Option<numeric::TransactionPlan>, EditError> {
    use CommandId::*;
    use cmd::number::{self, Horizontal};
    macro_rules! need {
        ($value:expr) => {
            match $value {
                Some(v) => v,
                None => return Ok(None),
            }
        };
    }
    let dir = match id {
        CursorCharRight
        | SelectCharRight
        | CursorGroupRight
        | SelectGroupRight
        | CursorLineBoundaryRight
        | SelectLineBoundaryRight => need!(g.direction(true)),
        CursorCharLeft
        | SelectCharLeft
        | CursorGroupLeft
        | SelectGroupLeft
        | CursorLineBoundaryLeft
        | SelectLineBoundaryLeft => need!(g.direction(false)),
        CursorCharBackward
        | SelectCharBackward
        | CursorSubwordBackward
        | SelectSubwordBackward
        | CursorGroupBackward
        | SelectGroupBackward
        | CursorLineUp
        | SelectLineUp
        | SelectPageUp
        | AddCursorAbove
        | CursorLineBoundaryBackward
        | SelectLineBoundaryBackward
        | CursorLineStart
        | SelectLineStart => Assoc::Before,
        _ => Assoc::After,
    };
    let extend = matches!(
        id,
        SelectCharLeft
            | SelectCharRight
            | SelectCharForward
            | SelectCharBackward
            | SelectGroupLeft
            | SelectGroupRight
            | SelectGroupForward
            | SelectGroupBackward
            | SelectGroupForwardWin
            | SelectSubwordForward
            | SelectSubwordBackward
            | SelectLineUp
            | SelectLineDown
            | SelectPageUp
            | SelectPageDown
            | SelectLineBoundaryForward
            | SelectLineBoundaryBackward
            | SelectLineBoundaryLeft
            | SelectLineBoundaryRight
            | SelectLineStart
            | SelectLineEnd
    );
    // Cursor character, group, subword and line motion collapse nonempty
    // ranges without a layout lookup. A missing provider matters only when
    // at least one head needs a measurement.
    macro_rules! walk {
        ($provider:expr) => {
            match $provider {
                Some(g) => g,
                None if !extend
                    && state
                        .snapshot()
                        .selection()
                        .ranges()
                        .iter()
                        .all(|r| r.is_some_and(|r| !r.is_empty())) =>
                {
                    return number::plan(id, state, g.main_direction)
                }
                None => return Ok(None),
            }
        };
    }
    match id {
        CursorCharLeft | CursorCharRight | CursorCharForward | CursorCharBackward
        | SelectCharLeft | SelectCharRight | SelectCharForward | SelectCharBackward => {
            number::horizontal(
                state,
                dir,
                extend,
                Horizontal::Char(walk!(g.horizontal.as_deref_mut())),
            )
        }
        CursorGroupLeft
        | CursorGroupRight
        | CursorGroupForward
        | CursorGroupBackward
        | SelectGroupLeft
        | SelectGroupRight
        | SelectGroupForward
        | SelectGroupBackward
        | CursorGroupForwardWin
        | SelectGroupForwardWin => number::horizontal(
            state,
            dir,
            extend,
            Horizontal::Group(
                walk!(g.horizontal.as_deref_mut()),
                matches!(id, SelectGroupForwardWin | CursorGroupForwardWin),
            ),
        ),
        CursorSubwordForward
        | CursorSubwordBackward
        | SelectSubwordForward
        | SelectSubwordBackward => number::horizontal(
            state,
            dir,
            extend,
            Horizontal::Subword(walk!(g.subword.as_deref_mut())),
        ),
        CursorLineBoundaryForward
        | SelectLineBoundaryForward
        | CursorLineBoundaryBackward
        | SelectLineBoundaryBackward
        | CursorLineBoundaryLeft
        | SelectLineBoundaryLeft
        | CursorLineBoundaryRight
        | SelectLineBoundaryRight
        | CursorLineStart
        | CursorLineEnd
        | SelectLineStart
        | SelectLineEnd => number::boundary(
            state,
            dir,
            extend,
            matches!(
                id,
                CursorLineStart | CursorLineEnd | SelectLineStart | SelectLineEnd
            ),
            need!(g.line_boundary.as_deref_mut()),
        ),
        SelectPageUp | SelectPageDown | CursorLineUp | CursorLineDown | SelectLineUp
        | SelectLineDown => number::vertical(
            state,
            dir,
            extend,
            matches!(id, SelectPageUp | SelectPageDown),
            walk!(g.vertical.as_deref_mut()),
        ),
        AddCursorAbove | AddCursorBelow => {
            number::add_cursor(state, dir, need!(g.vertical.as_deref_mut()))
        }
        _ => number::plan(id, state, g.main_direction),
    }
}

fn run_number(
    id: CommandId,
    state: &numeric::EditorState,
    view: &mut NumberView,
    focus: &mut TabFocusMode,
    geometry: &mut CommandGeometry<'_>,
    now: Duration,
) -> Result<Option<Option<NumberUpdate>>, EditError> {
    use CommandId::*;
    match id {
        Undo | Redo | UndoSelection | RedoSelection => {
            return history::replay_number(
                state,
                matches!(id, Redo | RedoSelection),
                matches!(id, UndoSelection | RedoSelection),
            )?
            .map(|tr| view.dispatch_prepared(tr).map(Some))
            .transpose()
            .map_err(Into::into);
        }
        TemporarilySetTabFocusMode => {
            temporarily_set_tab_focus_mode(focus, now);
            return Ok(Some(None));
        }
        ToggleTabFocusMode => {
            toggle_tab_focus_mode(focus);
            return Ok(Some(None));
        }
        _ => (),
    }
    let next = if let Ok(checked) = state.to_checked() {
        let unit = if id == IndentSelection {
            match cmd::indent_selection(checked)? {
                cmd::IndentSelection::ReadOnly => return Ok(None),
                cmd::IndentSelection::Unchanged => return Ok(Some(None)),
                cmd::IndentSelection::Changed(plan) => Some(plan),
            }
        } else {
            plan(id, checked, geometry, now)?
        };
        unit.as_ref().map(Into::into)
    } else {
        if matches!(id, CursorPageUp | CursorPageDown) {
            let Some(vertical) = geometry.vertical.as_deref_mut() else {
                return Ok(None);
            };
            let dir = if id == CursorPageDown {
                Assoc::After
            } else {
                Assoc::Before
            };
            return cmd::number::page(state, vertical, dir, command_millis(now))?
                .map(|tr| view.dispatch_prepared(tr).map(Some))
                .transpose()
                .map_err(Into::into);
        }
        if matches!(
            id,
            CursorSyntaxLeft
                | CursorSyntaxRight
                | SelectSyntaxLeft
                | SelectSyntaxRight
                | SelectParentSyntax
        ) {
            if id == SelectParentSyntax {
                crate::language::lezer::number_parent_syntax(state)?
            } else {
                let Some(dir) =
                    geometry.direction(matches!(id, CursorSyntaxRight | SelectSyntaxRight))
                else {
                    return Ok(None);
                };
                crate::language::lezer::number_syntax_motion(
                    state,
                    dir,
                    matches!(id, SelectSyntaxLeft | SelectSyntaxRight),
                )?
            }
        } else {
            signed_plan(id, state, geometry)?
        }
    };
    let Some(mut plan) = next else {
        return Ok(None);
    };
    if plan.annotation(Transaction::time_annotation()).is_none() {
        plan.annotations.push(command_time(now));
    }
    let tr = state.prepare_transaction([(TransactionCoordinates::Original, plan)], true)?;
    Ok(Some(Some(view.dispatch_prepared(tr)?)))
}
