use std::{fmt, ops::Range, sync::Arc, time::Instant};

use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{EditorState, TransactionPlan},
};

use codemirror_view::view::utf16::EditorView;

use crate::lint::action_events::ActionEvents;

use super::{BATCH, Diagnostic, panel};

/// The editor that owns the activated button. Each dispatch goes through the
/// host's normal transaction filters and listeners before the callback resumes.
/// `focus` moves platform focus; it is not a selection change.
pub trait ActionHost {
    fn view(&self) -> &EditorView;
    fn dispatch(&mut self, plan: TransactionPlan) -> Result<(), EditError>;
    fn focus(&mut self);

    /// A handle for use after the action returns. A `LintViewDriver` supplies
    /// it while routing actions through `with_host`. Use the borrowed host for
    /// immediate operations. A host with only borrowed access returns `None`.
    fn retained_view(&self) -> Option<super::providers::RetainedLintView> {
        None
    }
}

type Plan = dyn Fn(&EditorState, Range<usize>) -> Result<TransactionPlan, EditError> + Send + Sync;
type Run = dyn Fn(&mut dyn ActionHost, Range<usize>) -> Result<(), EditError> + Send + Sync;

enum Apply {
    State(Box<Plan>),
    View(Box<Run>),
}

/// A diagnostic action with an exact unit label and optional custom class.
#[derive(Clone)]
pub struct Action {
    pub name: Vec<u16>,
    pub mark_class: Option<Vec<u16>>,
    apply: Arc<Apply>,
}

/// Package-provided text for a native action button. The displayed label is
/// `Action::name`; underline at most one ASCII letter, at this UTF-16 index.
pub struct ActionButtonLabel {
    pub accessible_name: Vec<u16>,
    pub underline: Option<usize>,
}

impl Action {
    /// Pass the panel's assigned key, or `None` for a tooltip. Preserve the
    /// pin's leading space and quoted access-key suffix without translation.
    pub fn button_label(&self, key: Option<char>) -> ActionButtonLabel {
        let key = key.filter(char::is_ascii_alphabetic);
        let underline = key.and_then(|ch| self.name.iter().position(|&u| u == ch as u16));
        let mut accessible_name: Vec<u16> = " Action: ".encode_utf16().collect();
        accessible_name.extend_from_slice(&self.name);
        if let Some(i) = underline {
            accessible_name.extend(" (access key \"".encode_utf16());
            accessible_name.push(self.name[i]);
            accessible_name.extend(")\"".encode_utf16());
        }
        accessible_name.push(u16::from(b'.'));
        ActionButtonLabel {
            accessible_name,
            underline,
        }
    }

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
            apply: Arc::new(Apply::State(Box::new(apply))),
        }
    }

    /// Run in the owning host. The callback may dispatch zero or more plans and
    /// read the accepted view between dispatches, including in read-only editors.
    pub fn with_view(
        name: Vec<u16>,
        apply: impl Fn(&mut dyn ActionHost, Range<usize>) -> Result<(), EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            name,
            mark_class: None,
            apply: Arc::new(Apply::View(Box::new(apply))),
        }
    }

    pub fn run_at_marker_range(
        &self,
        host: &mut dyn ActionHost,
        diagnostic: &Arc<Diagnostic>,
    ) -> Result<bool, EditError> {
        // The rendered button reads the required body field. A bare public
        // effect can populate just the gutter; this is not a stale identity in
        // an installed (but empty) marker set. Report the missing field.
        let batch = host
            .view()
            .state()
            .field(&BATCH)?
            .ok_or(ConfigurationError::MissingField)?;
        let Some(range) = marker_range(&batch, diagnostic) else {
            return Ok(false);
        };
        match self.apply.as_ref() {
            Apply::State(plan) => host.dispatch(plan(host.view().state(), range)?)?,
            Apply::View(run) => run(host, range)?,
        }
        Ok(true)
    }

    pub(super) fn plan_at_marker_range(
        &self,
        state: &EditorState,
        diagnostic: &Arc<Diagnostic>,
    ) -> Result<Option<TransactionPlan>, EditError> {
        let Apply::State(apply) = self.apply.as_ref() else {
            return Ok(None);
        };
        state
            .field(&BATCH)?
            .and_then(|batch| marker_range(&batch, diagnostic))
            .map(|range| apply(state, range))
            .transpose()
    }
}

fn marker_range(batch: &super::BatchState, diagnostic: &Arc<Diagnostic>) -> Option<Range<usize>> {
    panel::find(&batch.markers, Some(diagnostic), 0).map(|row| row.anchor..row.head)
}

/// Button event state for a set of rendered diagnostic buttons.
#[derive(Debug, Default)]
pub(super) struct ButtonEvents(ActionEvents);

impl ButtonEvents {
    pub(super) fn plan(
        &mut self,
        state: &EditorState,
        rows: &[Arc<Diagnostic>],
        row: usize,
        button: usize,
        now: Instant,
    ) -> Result<Option<TransactionPlan>, EditError> {
        self.handle(rows, row, button, now, |action, d| {
            action.plan_at_marker_range(state, d)
        })
    }

    pub(super) fn run(
        &mut self,
        host: &mut dyn ActionHost,
        rows: &[Arc<Diagnostic>],
        row: usize,
        button: usize,
        now: Instant,
    ) -> Result<bool, EditError> {
        Ok(self
            .handle(rows, row, button, now, |action, d| {
                Ok(action.run_at_marker_range(host, d)?.then_some(()))
            })?
            .is_some())
    }

    fn handle<T>(
        &mut self,
        rows: &[Arc<Diagnostic>],
        row: usize,
        button: usize,
        now: Instant,
        run: impl FnOnce(&Action, &Arc<Diagnostic>) -> Result<Option<T>, EditError>,
    ) -> Result<Option<T>, EditError> {
        let Some(diagnostic) = rows.get(row) else {
            return Ok(None);
        };
        let Some(action) = diagnostic.actions.get(button) else {
            return Ok(None);
        };
        self.0
            .handle((row, button), now, || run(action, diagnostic))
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
