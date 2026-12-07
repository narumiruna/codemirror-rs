use std::sync::{Arc, LazyLock};

use crate::{
    EditError, EditorState, Extension, Range, StateEffectType, StateFieldReader, Transaction,
    view::{
        MarkDecoration,
        keymap::{KeyBinding, KeyEvent, KeyModifiers},
        panels::{Panel, PanelId, PanelPlacement, SHOW_PANEL},
    },
};

use super::{Diagnostic, LintState, enable_lint, next_diagnostic, select_diagnostic};

pub(crate) mod keys;
mod presentation;

use keys::{PanelKey, assigned_keys, legacy_event};

pub use presentation::{
    LintPanelPresentation, LintPanelRow, LintPanelRowContent, LintPanelRowId,
    lint_panel_presentation, plan_lint_panel_button, plan_lint_panel_row_selection,
};

/// The stock Diagnostics panel's identity in the view's panel list.
/// The open panel occupies a bottom slot and follows the view's panel settings.
pub fn lint_panel_id() -> PanelId {
    static ID: LazyLock<PanelId> = LazyLock::new(PanelId::new);
    *ID
}

pub(super) fn provide(field: StateFieldReader<LintState>) -> Extension {
    Extension::group([
        SHOW_PANEL.from_field(field, |lint| {
            lint.panel_open().then(|| Panel::Custom {
                id: lint_panel_id(),
                placement: PanelPlacement::Bottom,
            })
        }),
        presentation::extension(),
    ])
}

pub(super) static TOGGLE_PANEL: LazyLock<StateEffectType<bool>> =
    LazyLock::new(StateEffectType::new);

/// Open the lint panel, installing lint state if needed. Return `None` if it
/// is already open. The host can focus the panel in both cases.
pub fn open_lint_panel(state: &EditorState) -> Option<Transaction> {
    if LintState::get(state).is_some_and(|lint| lint.panel_open()) {
        return None;
    }
    Some(enable_lint(
        state,
        Transaction::default().with_effects([TOGGLE_PANEL.of(true)]),
    ))
}

/// Close the lint panel, or return `None` if it is not open.
pub fn close_lint_panel(state: &EditorState) -> Option<Transaction> {
    LintState::get(state)?
        .panel_open()
        .then(|| Transaction::default().with_effects([TOGGLE_PANEL.of(false)]))
}

/// Return the non-inclusive text mark for the tracked Diagnostics selection.
/// The mark uses the tracked range, not the editor selection. There is no
/// mark when the panel is closed or the tracked range is absent or empty.
/// The host draws the mark with the `cm-lintRange cm-lintRange-active` classes.
pub fn lint_panel_active_mark(state: &EditorState) -> Option<Range<MarkDecoration>> {
    let lint = LintState::get(state).filter(|lint| lint.panel_open())?;
    let range = &lint.selected()?.range;
    MarkDecoration::new("cm-lintRange cm-lintRange-active")
        .range(range.clone())
        .ok()
}

/// A handled key from the open Diagnostics panel. The host owns focus and
/// dispatches a returned transaction against the state used to plan it.
#[derive(Debug)]
pub enum LintPanelKeyAction<P = Transaction, D = Diagnostic> {
    /// Consume the key without dispatching a transaction.
    Keep,
    /// Select a row and scroll the editor to its diagnostic.
    Select(P),
    /// Return focus to the editor without closing the panel.
    FocusEditor,
    /// Close the panel and return focus to the editor.
    CloseAndFocusEditor(P),
    /// If the host allows the action, call `plan_action` to use the
    /// panel's current marker range.
    RunAction { diagnostic: Arc<D>, index: usize },
}

impl LintPanelKeyAction {
    /// Build the access-key action transaction for the selected row of the
    /// open panel. Unlike button events, access keys are not debounced.
    /// The action receives the first start and last end in current marker
    /// layer order, not the full extent returned by [`super::run_action`].
    /// Other key commands and stale action targets return `None`.
    pub fn plan_action(&self, state: &EditorState) -> Result<Option<Transaction>, EditError> {
        let Self::RunAction { diagnostic, index } = self else {
            return Ok(None);
        };
        let is_active = LintState::get(state).is_some_and(|lint| {
            lint.panel_open()
                && lint
                    .selected()
                    .is_some_and(|selected| Arc::ptr_eq(&selected.diagnostic, diagnostic))
        });
        match diagnostic.actions.get(*index).filter(|_| is_active) {
            Some(action) => action.plan_at_marker_range(state, diagnostic),
            None => Ok(None),
        }
    }
}

/// Assign the first unused ASCII letter in each action name, ignoring case
/// when checking for duplicates. Keep the original case for display. An
/// action with no unused letter has no access key.
pub fn lint_panel_action_keys(diagnostic: &Diagnostic) -> impl Iterator<Item = Option<char>> + '_ {
    assigned_keys(diagnostic.actions.iter().map(|action| action.name.bytes()))
}

/// Plan a key press in the focused Diagnostics panel, not in the editor.
/// `None` leaves the key unhandled. Keys with Control, Alt, or Meta are
/// unhandled. Shift does not change the binding. When available, the host's
/// layout-independent key name takes precedence for commands and access keys.
/// If the host has a browser key code, use [`lint_panel_legacy_key_action`]
/// before converting it to an editor key name. This function never runs actions.
pub fn lint_panel_key_action(
    state: &EditorState,
    event: KeyEvent<'_>,
) -> Option<LintPanelKeyAction> {
    let lint = LintState::get(state).filter(|lint| lint.panel_open())?;
    let movement = match PanelKey::from_event(event)? {
        PanelKey::Close => {
            return close_lint_panel(state).map(LintPanelKeyAction::CloseAndFocusEditor);
        }
        PanelKey::Focus => return Some(LintPanelKeyAction::FocusEditor),
        PanelKey::Move(movement) => movement,
        PanelKey::Access(key) => {
            let diagnostic = lint.selected_panel_diagnostic()?;
            let index = lint_panel_action_keys(diagnostic)
                .position(|letter| letter.is_some_and(|ch| ch.eq_ignore_ascii_case(&key)));
            return Some(index.map_or(LintPanelKeyAction::Keep, |index| {
                LintPanelKeyAction::RunAction {
                    diagnostic: diagnostic.clone(),
                    index,
                }
            }));
        }
    };
    let Some(selected) = lint.selected() else {
        return Some(LintPanelKeyAction::Keep);
    };
    let rows = lint.panel_diagnostics();
    let Some(index) = rows
        .iter()
        .position(|row| Arc::ptr_eq(row, &selected.diagnostic))
    else {
        return Some(LintPanelKeyAction::Keep);
    };
    let target = movement.target(index, rows.len());
    Some(
        select_diagnostic(state, &rows[target])
            .map_or(LintPanelKeyAction::Keep, LintPanelKeyAction::Select),
    )
}

/// Plan a browser key press in the focused Diagnostics panel using its raw
/// legacy `keyCode`. Use this only when the host supplies that code. Zero,
/// unknown codes, and editor key-code aliases are unhandled. The reported
/// key name does not affect the result. This function never runs actions.
pub fn lint_panel_legacy_key_action(
    state: &EditorState,
    code: u16,
    modifiers: KeyModifiers,
) -> Option<LintPanelKeyAction> {
    lint_panel_key_action(state, legacy_event(code, modifiers)?)
}

/// Commands used by the default lint keymap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LintCommand {
    OpenPanel,
    NextDiagnostic,
}

impl LintCommand {
    /// Build the state update. The host handles `OpenPanel` even if no
    /// transaction is necessary to focus an open panel.
    pub fn transaction(self, state: &EditorState) -> Option<Transaction> {
        match self {
            Self::OpenPanel => open_lint_panel(state),
            Self::NextDiagnostic => next_diagnostic(state),
        }
    }
}

/// The default editor bindings. The host dispatches the returned commands.
pub fn lint_keymap() -> [KeyBinding<LintCommand>; 2] {
    [
        KeyBinding {
            prevent_default: true,
            ..KeyBinding::new("Mod-Shift-m", LintCommand::OpenPanel)
        },
        KeyBinding::new("F8", LintCommand::NextDiagnostic),
    ]
}
