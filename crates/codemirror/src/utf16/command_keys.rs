//! Run installed editor, history, and supported Basic Setup bindings on a UTF-16 view.
//!
//! Register custom bindings with [`super::view::keymap::keymap_input`].
//! History commands also need [`super::history::installed_history`]. This
//! adapter does not route typed text or measure layout. Search and lint return
//! UI requests for the host to carry out. F8 publishes a separate lint hover
//! update when the accepted state has a hit. Basic Setup routes completion
//! through its view-owned source session unless the host supplies another one.

use std::{error::Error, fmt, ops::Range, sync::Arc, time::Duration};

use crate::{
    Annotation, Assoc, EditError, Transaction,
    autocomplete::AutocompleteCommand::DeleteBracketPair,
    commands::{
        Indentation,
        bindings::{
            CommandId, TabFocusMode, temporarily_set_tab_focus_mode, toggle_tab_focus_mode,
        },
    },
    language::{
        lezer::{cursor_lr_syntax_utf16, select_lr_parent_syntax_utf16, select_lr_syntax_utf16},
        markdown::{MarkdownMarkupCommand, select_markdown_parent_syntax_utf16},
    },
    lint::{
        LintCommand,
        utf16::batch::{
            hover::{active_navigation_hover, plan_navigation_hover},
            next_diagnostic,
            panel::{get_lint_panel, open_lint_panel},
        },
    },
    search::{SearchAction, SearchPanelInput},
    setup::{SetupCommand, map_binding},
    view::bidi::Direction,
};

use super::{
    EditorState, SelectionRange, TransactionPlan,
    close_brackets::prepare_delete_bracket_pair,
    commands as cmd, history,
    language::FoldCommand,
    search::RegExpCommandError,
    setup::BASIC_SETUP,
    view::{
        EditorView, ViewUpdate,
        keymap::{
            KeyBinding, KeyDispatchError, KeyDispatcher, KeyEvent, KeyPlatform, KeyResult,
            KeymapInputs, NativeCommand,
        },
    },
};

mod completion;
mod number;
mod search;
pub use number::NumberCommandKeyResult;

pub use completion::{
    CompletionCommitSession, CompletionKeyContext, SourceCompletionKeyContext,
    commit_completion_character,
};

/// Measurements for the view's current snapshot, in UTF-16 units. A command
/// that requires an omitted input declines. A supplied measurement provider
/// must follow its trait's rules; checked planner errors are not declines.
#[derive(Default)]
pub struct CommandGeometry<'a> {
    /// Full row heights visible in the installed completion popup, if mounted.
    pub completion_visible_rows: Option<usize>,
    /// Base text direction at the main head, also used for secondary ranges.
    pub main_direction: Option<Direction>,
    /// Visual cluster walk for character and group commands.
    pub horizontal: Option<&'a mut dyn cmd::GroupGeometry>,
    /// Visual walk with locale segmentation for explicit subword bindings.
    pub subword: Option<&'a mut dyn cmd::SubwordGeometry>,
    pub vertical: Option<&'a mut dyn cmd::VerticalGeometry>,
    pub line_boundary: Option<&'a mut dyn cmd::LineBoundaryGeometry>,
    /// Optional override for Delete Line. On wrapped lines, return the
    /// movement past the current block, not just a step to the next row.
    /// If omitted, Delete Line uses `vertical` and its wrap measurements.
    pub delete_line_down: Option<&'a mut dyn FnMut(SelectionRange) -> Option<SelectionRange>>,
    /// Displayed line block containing the given UTF-16 position, including
    /// folded spans. Both endpoints are inclusive. Return `None` for a block
    /// that was not measured. Unfold All does not query this provider.
    pub fold_line_block_at: Option<&'a mut dyn FnMut(usize) -> Option<Range<usize>>>,
}

impl CommandGeometry<'_> {
    fn direction(&self, right: bool) -> Option<Assoc> {
        self.main_direction.map(|direction| {
            if right == (direction == Direction::Ltr) {
                Assoc::After
            } else {
                Assoc::Before
            }
        })
    }
}

/// Host observations for one key event. The keymap scope does not imply focus.
pub struct CommandKeyContext<'a> {
    pub geometry: CommandGeometry<'a>,
    /// Status of the main Find field, if the open panel has one.
    pub search_panel_input: SearchPanelInput,
    /// Whether focus is inside the Search panel, including controls other
    /// than the main Find field. A focused Find field also implies this.
    pub search_panel_has_focus: bool,
    /// Host-owned completion session and observations, if available.
    pub completion: Option<CompletionKeyContext<'a>>,
}

impl Default for CommandKeyContext<'_> {
    fn default() -> Self {
        Self {
            geometry: CommandGeometry::default(),
            search_panel_input: SearchPanelInput::Missing,
            search_panel_has_focus: false,
            completion: None,
        }
    }
}

/// A request to the host, not an operation performed on the view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandHostAction {
    /// Select all text in the main Find field without a separate focus request.
    SelectSearchInput,
    /// Focus the existing main Find field and select all its text.
    FocusAndSelectSearchInput,
    /// Restore editor focus after closing Search from inside its panel.
    FocusEditor,
    /// Open the dialog, or select its input if it is already open. Retain
    /// the opening snapshot for [`super::search::goto_line`].
    OpenGotoLine,
    /// Focus the registered Diagnostics list if the host has rendered it.
    FocusLintPanel,
    /// Present the new keyboard hover from
    /// [`active_navigation_hover`] after processing both updates.
    ShowLintHover,
    /// Start an explicit completion query for the current state. The adapter
    /// does not start work, mark the session pending, or modify its ready list.
    StartCompletion,
}

#[derive(Default)]
struct Accepted {
    update: Option<ViewUpdate>,
    host_action: Option<CommandHostAction>,
    lint_hover_update: Option<ViewUpdate>,
}

/// The result of one key event. Use `key` to suppress default actions and
/// propagation; even a declined command or a key prefix can suppress them.
#[derive(Debug, Default)]
pub struct CommandKeyResult {
    pub key: KeyResult,
    /// A commit-character pick made before this key was routed. Process it
    /// before the command update and ordinary input for an unhandled key.
    pub commit_update: Option<ViewUpdate>,
    /// The editor or history command that accepted the key, if any.
    pub command: Option<CommandId>,
    /// The non-editor Basic Setup command that accepted the key, if any.
    pub setup_command: Option<SetupCommand>,
    /// Carry out this request after processing the updates, if any.
    pub host_action: Option<CommandHostAction>,
    /// The accepted command update, if it dispatched a transaction. A
    /// command can accept without dispatching, or dispatch a filtered no-op.
    pub update: Option<ViewUpdate>,
    /// The accepted activation update after F8 navigation, including a
    /// filtered no-op. Process it after `update`, which then describes the
    /// intermediate snapshot.
    pub lint_hover_update: Option<ViewUpdate>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommandKeyError {
    Keymap(KeyDispatchError),
    Command {
        id: CommandId,
        error: EditError,
    },
    Setup {
        id: SetupCommand,
        error: EditError,
    },
    Search {
        action: SearchAction,
        error: RegExpCommandError,
    },
}

impl fmt::Display for CommandKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Keymap(error) => error.fmt(f),
            Self::Command { id, error } => write!(f, "{}: {error:?}", id.upstream_name()),
            Self::Setup { id, error } => write!(f, "{id:?}: {error:?}"),
            Self::Search { action, error } => write!(f, "{action:?}: {error}"),
        }
    }
}

impl Error for CommandKeyError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Keymap(error) => Some(error),
            Self::Search { error, .. } => Some(error),
            Self::Command { .. } | Self::Setup { .. } => None,
        }
    }
}

/// Keep one dispatcher per view. It interleaves `CommandId` and
/// [`SetupCommand`] and runnable [`NativeCommand`] groups in extension precedence order. An editor command
/// has the same identity in either group. Other binding types are ignored.
/// Pair deletion, Search, folds, lint, and ready completion require installed
/// [`super::setup::basic_setup`]. Other non-editor commands decline. To
/// override stock completion bindings, register a highest-precedence group
/// before Basic Setup.
pub struct CommandKeyDispatcher {
    keys: KeyDispatcher<RoutedCommand>,
    tab_focus: TabFocusMode,
}

#[derive(Clone, Eq, PartialEq)]
enum RoutedCommand {
    Installed(SetupCommand),
    Native(NativeCommand),
}

impl CommandKeyDispatcher {
    pub fn new(platform: KeyPlatform) -> Self {
        Self {
            keys: KeyDispatcher::with_binding_groups(platform, command_bindings),
            tab_focus: TabFocusMode::default(),
        }
    }

    pub fn tab_focus_mode(&self) -> TabFocusMode {
        self.tab_focus
    }

    /// Clear a pending key prefix, for example when the view loses focus.
    pub fn clear_sequence(&mut self) {
        self.keys.clear_sequence();
    }

    /// Give the host's key-down event and monotonic time to the adapter.
    /// Use `"editor"` for the default scope. Tab focus mode bypasses editor
    /// bindings only; the host handles focus traversal. Missing geometry
    /// never causes a fallback to logical movement in this adapter. Command
    /// plans use `now` (in milliseconds) for history grouping. Stamp your
    /// own transactions from the same clock if they should group with these.
    /// Use [`Self::dispatch_with_context`] to supply a completion session or
    /// report Search field and panel focus. An installed source session checks
    /// commit keys before dispatch. For a host-supplied session, call
    /// [`commit_completion_character`] yourself.
    pub fn dispatch(
        &mut self,
        view: &mut EditorView,
        scope: &str,
        event: KeyEvent<'_>,
        now: Duration,
        geometry: CommandGeometry<'_>,
    ) -> Result<CommandKeyResult, CommandKeyError> {
        self.dispatch_with_context(
            view,
            scope,
            event,
            now,
            CommandKeyContext {
                geometry,
                ..Default::default()
            },
        )
    }

    /// Like [`Self::dispatch`], with host-supplied completion and Search context.
    /// Use `"search-panel"` to route a panel key first. This runs only the
    /// scoped bindings. If `result.key.handled` is false, the host can run
    /// the stock field's Enter fallback with [`super::search::SearchPanelForm::enter`].
    pub fn dispatch_with_context(
        &mut self,
        view: &mut EditorView,
        scope: &str,
        event: KeyEvent<'_>,
        now: Duration,
        context: CommandKeyContext<'_>,
    ) -> Result<CommandKeyResult, CommandKeyError> {
        self.dispatch_current(view, scope, event, now, context, None)
    }

    /// Use a source session instead of the ready-only completion context.
    /// Explicit start queues work and Escape can cancel pending work. The
    /// host forwards the accepted steps, polls deadlines, and draws the list.
    pub fn dispatch_with_completion_sources<'a>(
        &mut self,
        view: &mut EditorView,
        scope: &str,
        event: KeyEvent<'_>,
        now: Duration,
        context: CommandKeyContext<'a>,
        completion: SourceCompletionKeyContext<'a>,
    ) -> Result<CommandKeyResult, CommandKeyError> {
        self.dispatch_current(view, scope, event, now, context, Some(completion))
    }

    fn dispatch_current<'a>(
        &mut self,
        view: &mut EditorView,
        scope: &str,
        event: KeyEvent<'_>,
        now: Duration,
        mut context: CommandKeyContext<'a>,
        mut source_completion: Option<SourceCompletionKeyContext<'a>>,
    ) -> Result<CommandKeyResult, CommandKeyError> {
        let mut result = CommandKeyResult::default();
        if scope == "editor" && source_completion.is_none() && context.completion.is_none() {
            result.commit_update = completion::commit_installed(
                view,
                event.name,
                event.modifiers,
                self.keys.platform(),
                now,
            )
            .map_err(|error| CommandKeyError::Setup {
                id: SetupCommand::Completion(
                    crate::autocomplete::AutocompleteCommand::AcceptCompletion,
                ),
                error,
            })?;
        }
        if scope == "editor" && self.tab_focus.bypass_key_bindings(event, now) {
            return Ok(result);
        }
        let bindings_state = view.state().clone();
        let mut failure = None;
        result.key = self
            .keys
            .dispatch(&bindings_state, scope, event, now, |command| {
                let id = match command {
                    RoutedCommand::Installed(id) => *id,
                    RoutedCommand::Native(command) => return command.run(view),
                };
                // A preceding handler may dispatch and decline. The keymap stays
                // fixed for the event; the next command reads the current state.
                let start = view.state().clone();
                if !start.same_snapshot(&bindings_state) {
                    context.geometry = CommandGeometry::default();
                }
                let outcome = match id {
                    SetupCommand::Editor(id) => run(
                        id,
                        &start,
                        view,
                        &mut self.tab_focus,
                        &mut context.geometry,
                        now,
                    )
                    .map_err(|error| CommandKeyError::Command { id, error }),
                    _ => match id {
                        SetupCommand::Search(action) => {
                            search::run(action, &start, view, &context, now)
                                .map_err(|error| CommandKeyError::Search { action, error })
                        }
                        SetupCommand::Snippet(command) => command
                            .prepare(&start, &[command_time(now)])
                            .and_then(|candidate| {
                                candidate
                                    .map(|candidate| view.dispatch_prepared(candidate))
                                    .transpose()
                            })
                            .map(|update| {
                                update.map(|update| Accepted {
                                    update: Some(update),
                                    ..Default::default()
                                })
                            })
                            .map_err(|error| CommandKeyError::Setup { id, error }),
                        SetupCommand::Lint(command) => run_lint(command, &start, view, now)
                            .map_err(|error| CommandKeyError::Setup { id, error }),
                        SetupCommand::Completion(command) if command != DeleteBracketPair => {
                            let route = if let Some(ctx) = source_completion.as_mut() {
                                Some(completion::KeyRoute::Sources(ctx))
                            } else {
                                context.completion.as_mut().map(completion::KeyRoute::Ready)
                            };
                            completion::run(
                                command,
                                &start,
                                view,
                                route,
                                now,
                                context.geometry.completion_visible_rows,
                            )
                            .map_err(|error| CommandKeyError::Setup { id, error })
                        }
                        _ => run_setup(id, &start, view, &mut context.geometry, now)
                            .map(|update| {
                                update.map(|update| Accepted {
                                    update: Some(update),
                                    ..Default::default()
                                })
                            })
                            .map_err(|error| CommandKeyError::Setup { id, error }),
                    }
                    .map(|outcome| {
                        outcome.map(|accepted| {
                            result.host_action = accepted.host_action;
                            result.lint_hover_update = accepted.lint_hover_update;
                            accepted.update
                        })
                    }),
                };
                match outcome {
                    Ok(Some(update)) => {
                        match id {
                            SetupCommand::Editor(id) => result.command = Some(id),
                            _ => result.setup_command = Some(id),
                        }
                        result.update = update;
                        true
                    }
                    Ok(None) => false,
                    Err(error) => {
                        failure = Some(error);
                        true // Stop the chain rather than hide a command error behind a fallback.
                    }
                }
            })
            .map_err(CommandKeyError::Keymap)?;
        if let Some(error) = failure {
            return Err(error);
        }
        if scope == "editor" && !result.key.handled {
            self.tab_focus.handle_unhandled_key(event, now);
        }
        Ok(result)
    }
}

fn command_bindings(inputs: &KeymapInputs) -> Vec<KeyBinding<RoutedCommand>> {
    let mut bindings = Vec::new();
    for group in inputs.iter() {
        if let Some(keys) = group.downcast_ref::<Vec<KeyBinding<CommandId>>>() {
            bindings.extend(keys.iter().cloned().map(|key| {
                map_binding(key, |id| RoutedCommand::Installed(SetupCommand::Editor(id)))
            }));
        } else if let Some(keys) = group
            .downcast_ref::<Vec<KeyBinding<crate::autocomplete::snippet::utf16::SnippetCommand>>>()
        {
            bindings.extend(keys.iter().cloned().map(|key| {
                map_binding(key, |id| {
                    RoutedCommand::Installed(SetupCommand::Snippet(id))
                })
            }));
        } else if let Some(keys) =
            group.downcast_ref::<Vec<KeyBinding<crate::autocomplete::AutocompleteCommand>>>()
        {
            bindings.extend(keys.iter().cloned().map(|key| {
                map_binding(key, |id| {
                    RoutedCommand::Installed(SetupCommand::Completion(id))
                })
            }));
        } else if let Some(keys) = group.downcast_ref::<Vec<KeyBinding<MarkdownMarkupCommand>>>() {
            bindings.extend(keys.iter().cloned().map(|key| {
                map_binding(key, |id| {
                    RoutedCommand::Installed(SetupCommand::Markdown(id))
                })
            }));
        } else if let Some(keys) = group.downcast_ref::<Vec<KeyBinding<SetupCommand>>>() {
            bindings.extend(
                keys.iter()
                    .cloned()
                    .map(|key| map_binding(key, RoutedCommand::Installed)),
            );
        } else if let Some(keys) = group.downcast_ref::<Vec<KeyBinding<NativeCommand>>>() {
            bindings.extend(
                keys.iter()
                    .cloned()
                    .map(|key| map_binding(key, RoutedCommand::Native)),
            );
        }
    }
    bindings
}

fn command_millis(now: Duration) -> u64 {
    u64::try_from(now.as_millis()).unwrap_or(u64::MAX)
}

fn command_time(now: Duration) -> Annotation {
    Transaction::time_annotation().of(command_millis(now))
}

fn run_setup(
    id: SetupCommand,
    state: &EditorState,
    view: &mut EditorView,
    geometry: &mut CommandGeometry<'_>,
    now: Duration,
) -> Result<Option<ViewUpdate>, EditError> {
    use SetupCommand::*;

    if let Markdown(command) = id {
        return command
            .plan_utf16(state)?
            .map(|plan| publish(plan, state, view, now))
            .transpose();
    }
    if !*state.facet(&BASIC_SETUP)? {
        return Ok(None);
    }
    let fold = match id {
        Completion(DeleteBracketPair) => {
            return prepare_delete_bracket_pair(state, &[command_time(now)])?
                .map(|candidate| view.dispatch_prepared(candidate))
                .transpose();
        }
        Fold => FoldCommand::FoldCode,
        Unfold => FoldCommand::UnfoldCode,
        FoldAll => FoldCommand::FoldAll,
        UnfoldAll => FoldCommand::UnfoldAll,
        _ => return Ok(None),
    };
    let mut missing = false;
    let plan = fold.plan_utf16(state, |pos| {
        let block = geometry
            .fold_line_block_at
            .as_deref_mut()
            .and_then(|at| at(pos));
        missing |= block.is_none();
        block
    });
    // The planner rejects both missing and invalid bounds. Only missing
    // measurements permit the next binding to run.
    let plan = match plan {
        Err(EditError::InvalidRange) if missing => return Ok(None),
        plan => plan?,
    };
    plan.map(|plan| publish(plan, state, view, now)).transpose()
}

fn run_lint(
    command: LintCommand,
    state: &EditorState,
    view: &mut EditorView,
    now: Duration,
) -> Result<Option<Accepted>, EditError> {
    if !*state.facet(&BASIC_SETUP)? {
        return Ok(None);
    }
    match command {
        LintCommand::OpenPanel => {
            let update = open_lint_panel(state)?
                .map(|plan| publish(plan, state, view, now))
                .transpose()?;
            // Opening accepts without an update if already open. Focus the
            // mounted panel, not the panel requested by the proposed plan.
            Ok(Some(Accepted {
                update,
                host_action: get_lint_panel(view)
                    .is_some()
                    .then_some(CommandHostAction::FocusLintPanel),
                ..Default::default()
            }))
        }
        LintCommand::NextDiagnostic => {
            let Some(plan) = next_diagnostic(state)? else {
                return Ok(None);
            };
            let target = plan
                .selection
                .as_ref()
                .expect("diagnostic destination")
                .main();
            let update = publish(plan, state, view, now)?;
            let start = update.state();
            let lint_hover_update = plan_navigation_hover(start, target)?
                .map(|plan| publish(plan, start, view, now))
                .transpose()?;
            let mut host_action = None;
            if let Some(activation) = &lint_hover_update
                && let Some(hover) = active_navigation_hover(activation.state())?
                && !active_navigation_hover(start)?.is_some_and(|old| Arc::ptr_eq(&old, &hover))
            {
                host_action = Some(CommandHostAction::ShowLintHover);
            }
            Ok(Some(Accepted {
                update: Some(update),
                host_action,
                lint_hover_update,
            }))
        }
    }
}

fn publish(
    mut plan: TransactionPlan,
    state: &EditorState,
    view: &mut EditorView,
    now: Duration,
) -> Result<ViewUpdate, EditError> {
    if plan.annotation(Transaction::time_annotation()).is_none() {
        plan.annotations.push(command_time(now));
    }
    view.dispatch_prepared(state.prepare_transaction(&[plan.as_spec()])?)
}

// The outer Option denotes acceptance; the inner one denotes publication.
fn run(
    id: CommandId,
    state: &EditorState,
    view: &mut EditorView,
    tab_focus: &mut TabFocusMode,
    geometry: &mut CommandGeometry<'_>,
    now: Duration,
) -> Result<Option<Option<ViewUpdate>>, EditError> {
    use CommandId::*;

    let candidate = match id {
        Undo => history::undo(state)?,
        Redo => history::redo(state)?,
        UndoSelection => history::undo_selection(state)?,
        RedoSelection => history::redo_selection(state)?,
        TemporarilySetTabFocusMode => {
            temporarily_set_tab_focus_mode(tab_focus, now);
            return Ok(Some(None));
        }
        ToggleTabFocusMode => {
            toggle_tab_focus_mode(tab_focus);
            return Ok(Some(None));
        }
        _ => {
            let plan = if id == IndentSelection {
                match cmd::indent_selection(state)? {
                    cmd::IndentSelection::ReadOnly => return Ok(None),
                    cmd::IndentSelection::Unchanged => return Ok(Some(None)),
                    cmd::IndentSelection::Changed(plan) => Some(plan),
                }
            } else {
                plan(id, state, geometry, now)?
            };
            return plan
                .map(|plan| publish(plan, state, view, now).map(Some))
                .transpose();
        }
    };
    // Do not extract the plan: history's hooks can have evaluated this exact result.
    candidate
        .map(|candidate| view.dispatch_prepared(candidate).map(Some))
        .transpose()
}

fn plan(
    id: CommandId,
    state: &EditorState,
    geometry: &mut CommandGeometry<'_>,
    now: Duration,
) -> Result<Option<TransactionPlan>, EditError> {
    use CommandId::*;

    macro_rules! need {
        ($input:expr) => {
            match $input {
                Some(input) => input,
                None => return Ok(None),
            }
        };
    }
    macro_rules! vertical {
        ($command:ident) => {
            cmd::$command(state, need!(geometry.vertical.as_deref_mut()))
        };
    }

    match id {
        CursorCharForwardLogical => cmd::cursor_char_logical(state, Assoc::After),
        CursorCharBackwardLogical => cmd::cursor_char_logical(state, Assoc::Before),
        SelectCharForwardLogical => cmd::select_char_logical(state, Assoc::After),
        SelectCharBackwardLogical => cmd::select_char_logical(state, Assoc::Before),
        CursorGroupForwardWin => {
            cmd::cursor_group_forward_win(state, need!(geometry.horizontal.as_deref_mut()))
        }
        SelectGroupForwardWin => {
            cmd::select_group_forward_win(state, need!(geometry.horizontal.as_deref_mut()))
        }
        DeleteGroupForwardWin => {
            cmd::delete_group_forward_win(state, need!(geometry.horizontal.as_deref_mut()))
        }
        CursorSubwordForward
        | CursorSubwordBackward
        | SelectSubwordForward
        | SelectSubwordBackward => {
            let geometry = need!(geometry.subword.as_deref_mut());
            let direction = if matches!(id, CursorSubwordForward | SelectSubwordForward) {
                Assoc::After
            } else {
                Assoc::Before
            };
            if matches!(id, CursorSubwordForward | CursorSubwordBackward) {
                cmd::cursor_subword(state, direction, geometry)
            } else {
                cmd::select_subword(state, direction, geometry)
            }
        }
        CursorCharLeft | CursorCharRight | SelectCharLeft | SelectCharRight | CursorGroupLeft
        | CursorGroupRight | SelectGroupLeft | SelectGroupRight | CursorCharForward
        | CursorCharBackward | SelectCharForward | SelectCharBackward | CursorGroupForward
        | CursorGroupBackward | SelectGroupForward | SelectGroupBackward => {
            let direction = match id {
                CursorCharLeft | SelectCharLeft | CursorGroupLeft | SelectGroupLeft => {
                    need!(geometry.direction(false))
                }
                CursorCharRight | SelectCharRight | CursorGroupRight | SelectGroupRight => {
                    need!(geometry.direction(true))
                }
                CursorCharForward | SelectCharForward | CursorGroupForward | SelectGroupForward => {
                    Assoc::After
                }
                _ => Assoc::Before,
            };
            let horizontal = need!(geometry.horizontal.as_deref_mut());
            let command = match id {
                CursorCharLeft | CursorCharRight | CursorCharForward | CursorCharBackward => {
                    cmd::cursor_char
                }
                SelectCharLeft | SelectCharRight | SelectCharForward | SelectCharBackward => {
                    cmd::select_char
                }
                CursorGroupLeft | CursorGroupRight | CursorGroupForward | CursorGroupBackward => {
                    cmd::cursor_group
                }
                _ => cmd::select_group,
            };
            command(state, direction, horizontal)
        }
        CursorSyntaxLeft | CursorSyntaxRight | SelectSyntaxLeft | SelectSyntaxRight => {
            let direction =
                need!(geometry.direction(matches!(id, CursorSyntaxRight | SelectSyntaxRight)));
            if matches!(id, CursorSyntaxLeft | CursorSyntaxRight) {
                cursor_lr_syntax_utf16(state, direction)
            } else {
                select_lr_syntax_utf16(state, direction)
            }
        }
        CursorLineBoundaryLeft
        | CursorLineBoundaryRight
        | SelectLineBoundaryLeft
        | SelectLineBoundaryRight
        | CursorLineBoundaryBackward
        | CursorLineBoundaryForward
        | SelectLineBoundaryBackward
        | SelectLineBoundaryForward
        | CursorLineStart
        | CursorLineEnd
        | SelectLineStart
        | SelectLineEnd
        | DeleteLineBoundaryBackward
        | DeleteLineBoundaryForward
        | DeleteToLineStart
        | DeleteToLineEnd => {
            let direction = match id {
                CursorLineBoundaryLeft | SelectLineBoundaryLeft => need!(geometry.direction(false)),
                CursorLineBoundaryRight | SelectLineBoundaryRight => {
                    need!(geometry.direction(true))
                }
                CursorLineBoundaryBackward
                | SelectLineBoundaryBackward
                | CursorLineStart
                | SelectLineStart
                | DeleteToLineStart
                | DeleteLineBoundaryBackward => Assoc::Before,
                _ => Assoc::After,
            };
            let boundary = need!(geometry.line_boundary.as_deref_mut());
            let command = match id {
                CursorLineStart | CursorLineEnd => cmd::cursor_line_block_edge,
                SelectLineStart | SelectLineEnd => cmd::select_line_block_edge,
                DeleteToLineStart | DeleteToLineEnd => cmd::delete_line_block_edge,
                DeleteLineBoundaryBackward | DeleteLineBoundaryForward => cmd::delete_line_boundary,
                CursorLineBoundaryLeft
                | CursorLineBoundaryRight
                | CursorLineBoundaryBackward
                | CursorLineBoundaryForward => cmd::cursor_line_boundary,
                _ => cmd::select_line_boundary,
            };
            command(state, direction, boundary)
        }
        CursorLineUp => vertical!(cursor_line_up),
        CursorLineDown => vertical!(cursor_line_down),
        SelectLineUp => vertical!(select_line_up),
        SelectLineDown => vertical!(select_line_down),
        CursorPageUp | CursorPageDown => cmd::cursor_page_at_time(
            state,
            need!(geometry.vertical.as_deref_mut()),
            if id == CursorPageUp {
                Assoc::Before
            } else {
                Assoc::After
            },
            command_millis(now),
        ),
        SelectPageUp => vertical!(select_page_up),
        SelectPageDown => vertical!(select_page_down),
        AddCursorAbove => vertical!(add_cursor_above),
        AddCursorBelow => vertical!(add_cursor_below),
        DeleteLine => match geometry.delete_line_down.as_deref_mut() {
            Some(move_down) => cmd::delete_line_with(state, move_down),
            None => vertical!(delete_line),
        },
        MoveLineUp => cmd::move_line_up(state),
        MoveLineDown => cmd::move_line_down(state),
        CopyLineUp => cmd::copy_line_up(state),
        CopyLineDown => cmd::copy_line_down(state),
        InsertBlankLine => cmd::insert_blank_line(state),
        InsertNewlineAndIndent => cmd::insert_newline_and_indent(state),
        SelectAll => cmd::select_all(state).map(Some),
        SelectLine => cmd::select_line(state).map(Some),
        CursorDocStart => cmd::cursor_doc_start(state).map(Some),
        CursorDocEnd => cmd::cursor_doc_end(state).map(Some),
        SelectDocStart => cmd::select_doc_start(state).map(Some),
        SelectDocEnd => cmd::select_doc_end(state).map(Some),
        SimplifySelection => cmd::simplify_selection(state),
        SelectParentSyntax => match select_markdown_parent_syntax_utf16(state)? {
            Some(plan) => Ok(Some(plan)),
            None => select_lr_parent_syntax_utf16(state),
        },
        CursorMatchingBracket => cmd::cursor_matching_bracket(state),
        SelectMatchingBracket => cmd::select_matching_bracket(state),
        InsertNewline => cmd::insert_newline(state).map(Some),
        InsertNewlineKeepIndent => cmd::insert_newline_keep_indent(state).map(Some),
        InsertTab => cmd::insert_tab(state, Indentation::for_utf16_state(state)?),
        DeleteTrailingWhitespace => cmd::delete_trailing_whitespace(state),
        DeleteCharBackwardStrict => cmd::delete_char_backward_strict(state),
        IndentMore | IndentLess if state.read_only() => Ok(None),
        IndentMore => cmd::indent_more(state, Indentation::for_utf16_state(state)?),
        IndentLess => cmd::indent_less(state, Indentation::for_utf16_state(state)?),
        ToggleComment
        | ToggleBlockComment
        | ToggleBlockCommentByLine
        | ToggleLineComment
        | BlockComment
        | BlockUncomment
        | LineComment
        | LineUncomment => {
            let mode = match id {
                BlockComment | LineComment => cmd::CommentMode::Comment,
                BlockUncomment | LineUncomment => cmd::CommentMode::Uncomment,
                _ => cmd::CommentMode::Toggle,
            };
            let style = match id {
                ToggleComment => cmd::CommentStyle::PreferLine,
                ToggleBlockCommentByLine => cmd::CommentStyle::BlockByLine,
                ToggleLineComment | LineComment | LineUncomment => cmd::CommentStyle::Line,
                _ => cmd::CommentStyle::Block,
            };
            cmd::comment_with_language_data(state, mode, style)
        }
        DeleteCharBackward => cmd::delete_char_backward(state),
        DeleteCharForward => cmd::delete_char_forward(state),
        DeleteGroupBackward => cmd::delete_group_backward(state),
        DeleteGroupForward => cmd::delete_group_forward(state),
        SplitLine => cmd::split_line(state),
        TransposeChars => cmd::transpose_chars(state),
        Undo
        | Redo
        | UndoSelection
        | RedoSelection
        | ToggleTabFocusMode
        | TemporarilySetTabFocusMode
        | IndentSelection => {
            unreachable!("handled before planning")
        }
    }
}
