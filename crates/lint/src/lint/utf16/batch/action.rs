use std::{fmt, ops::Range, sync::Arc, time::Instant};

use codemirror_state::{
    EditError,
    utf16::{EditorState, TransactionPlan},
};

use crate::lint::action_events::ActionEvents;

use super::{BATCH, Diagnostic, panel};

type Apply = dyn Fn(&EditorState, Range<usize>) -> Result<TransactionPlan, EditError> + Send + Sync;

/// A diagnostic action with an exact unit label and optional custom class.
#[derive(Clone)]
pub struct Action {
    pub name: Vec<u16>,
    pub mark_class: Option<Vec<u16>>,
    apply: Arc<Apply>,
}

impl Action {
    /// Build a plan using the current state and the marker endpoints in
    /// stored layer order. The second endpoint can precede the first.
    pub fn new(
        name: Vec<u16>,
        apply: impl Fn(&EditorState, Range<usize>) -> Result<TransactionPlan, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            name,
            mark_class: None,
            apply: Arc::new(apply),
        }
    }

    pub(super) fn plan_at_marker_range(
        &self,
        state: &EditorState,
        diagnostic: &Arc<Diagnostic>,
    ) -> Result<Option<TransactionPlan>, EditError> {
        let Some(batch) = state.field(&BATCH)? else {
            return Ok(None);
        };
        panel::find(&batch.markers, Some(diagnostic), 0)
            .map(|row| (self.apply)(state, row.anchor..row.head))
            .transpose()
    }
}

/// Button event state for one rendered body or gutter tooltip.
#[derive(Debug, Default)]
pub(super) struct TooltipActions(ActionEvents);

impl TooltipActions {
    pub(super) fn plan(
        &mut self,
        state: &EditorState,
        rows: &[Arc<Diagnostic>],
        row: usize,
        button: usize,
        now: Instant,
    ) -> Result<Option<TransactionPlan>, EditError> {
        let Some(diagnostic) = rows.get(row) else {
            return Ok(None);
        };
        let Some(action) = diagnostic.actions.get(button) else {
            return Ok(None);
        };
        self.0.handle((row, button), now, || {
            action.plan_at_marker_range(state, diagnostic)
        })
    }
}

impl PartialEq for Action {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.mark_class == other.mark_class
            && Arc::ptr_eq(&self.apply, &other.apply)
    }
}

impl Eq for Action {}

impl fmt::Debug for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Action")
            .field("name", &self.name)
            .field("mark_class", &self.mark_class)
            .finish_non_exhaustive()
    }
}
