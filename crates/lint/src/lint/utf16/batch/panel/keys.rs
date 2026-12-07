use std::sync::Arc;

use codemirror_state::{
    EditError,
    utf16::{EditorState, TransactionPlan},
};
use codemirror_view::view::keymap::{KeyEvent, KeyModifiers};

use super::{
    super::{BATCH, Diagnostic},
    close_lint_panel, find, lint_panel_selection, rows, select_panel_diagnostic,
};
use crate::lint::{
    LintPanelKeyAction,
    panel::keys::{PanelKey, assigned_keys, legacy_event},
};

/// A key handled by the focused UTF-16 Diagnostics list. The host applies
/// selection and close plans, and delivers focus to the requested control.
pub type PanelKeyAction = LintPanelKeyAction<TransactionPlan, Diagnostic>;

impl PanelKeyAction {
    /// Plan a state-only access key. Use `run_action` for either callback type.
    /// Use the original identity's current
    /// marker range. Ignore an action that is no longer the selected row.
    pub fn plan_action(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        match self.selected_action(state)? {
            Some((action, diagnostic)) => action.plan_at_marker_range(state, diagnostic),
            None => Ok(None),
        }
    }

    /// Run the selected row's action in the live editor, including host focus requests.
    pub fn run_action(&self, host: &mut dyn super::super::ActionHost) -> Result<bool, EditError> {
        match self.selected_action(host.view().state())? {
            Some((action, diagnostic)) => action.run_at_marker_range(host, diagnostic),
            None => Ok(false),
        }
    }

    fn selected_action(
        &self,
        state: &EditorState,
    ) -> Result<Option<(&super::super::Action, &Arc<Diagnostic>)>, EditError> {
        let Self::RunAction { diagnostic, index } = self else {
            return Ok(None);
        };
        if !lint_panel_selection(state)?.is_some_and(|row| Arc::ptr_eq(&row.diagnostic, diagnostic))
        {
            return Ok(None);
        }
        Ok(diagnostic
            .actions
            .get(*index)
            .map(|action| (action, diagnostic)))
    }
}

/// Return one access key per button. Non-ASCII code units, including unpaired
/// surrogates, do not participate. Preserve the letter's case for display.
pub fn lint_panel_action_keys(diagnostic: &Diagnostic) -> impl Iterator<Item = Option<char>> + '_ {
    assigned_keys(
        diagnostic
            .actions
            .iter()
            .map(|a| a.name.iter().filter_map(|u| u8::try_from(*u).ok())),
    )
}

/// Route an event in the focused Diagnostics list, not in the editor. Like
/// the stock panel this handles navigation and action keys in read-only panes.
/// The action itself or a host transaction filter may reject edits.
pub fn lint_panel_key_action(
    state: &EditorState,
    event: KeyEvent<'_>,
) -> Result<Option<PanelKeyAction>, EditError> {
    let Some(key) = PanelKey::from_event(event) else {
        return Ok(None);
    };
    let Some(batch) = state.field(&BATCH)?.filter(|b| b.panel_open) else {
        return Ok(None);
    };
    Ok(Some(match key {
        PanelKey::Close => {
            return Ok(close_lint_panel(state)?.map(PanelKeyAction::CloseAndFocusEditor));
        }
        PanelKey::Focus => PanelKeyAction::FocusEditor,
        PanelKey::Access(key) => {
            let Some(row) = &batch.selected else {
                return Ok(None);
            };
            if find(&batch.markers, Some(&row.diagnostic), 0).is_none() {
                return Ok(None);
            }
            let index = lint_panel_action_keys(&row.diagnostic)
                .position(|letter| letter.is_some_and(|c| c.eq_ignore_ascii_case(&key)));
            index.map_or(PanelKeyAction::Keep, |index| PanelKeyAction::RunAction {
                diagnostic: row.diagnostic.clone(),
                index,
            })
        }
        PanelKey::Move(movement) => {
            let visible = rows(&batch.markers);
            let index = batch
                .selected
                .as_ref()
                .and_then(|row| visible.iter().position(|d| Arc::ptr_eq(d, &row.diagnostic)));
            let Some(index) = index else {
                return Ok(Some(PanelKeyAction::Keep));
            };
            let target = movement.target(index, visible.len());
            select_panel_diagnostic(state, &visible[target])?
                .map_or(PanelKeyAction::Keep, PanelKeyAction::Select)
        }
    }))
}

/// Prefer this entry point when the host supplies the browser's legacy
/// `keyCode`. Unrecognized codes do not fall back to the reported key name.
pub fn lint_panel_legacy_key_action(
    state: &EditorState,
    code: u16,
    modifiers: KeyModifiers,
) -> Result<Option<PanelKeyAction>, EditError> {
    match legacy_event(code, modifiers) {
        Some(event) => lint_panel_key_action(state, event),
        None => Ok(None),
    }
}
