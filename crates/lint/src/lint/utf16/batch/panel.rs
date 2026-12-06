//! Host-rendered Diagnostics panel and its lossless selection requests.

use std::{
    collections::HashSet,
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    EditError,
    utf16::{EditorState, Extension, RangeSet, StateEffectType, StateFieldReader, TransactionPlan},
};
use codemirror_view::view::utf16::{
    EditorView, ViewUpdate,
    panels::{Panel, PanelFactory, PanelId, PanelPlacement, SHOW_PANEL, get_panel},
};

use crate::lint::markers;

use super::{
    BATCH, BatchState, Diagnostic, DiagnosticMarker,
    config::{CONFIG, Input},
    plan, select,
};

static LINT_PANEL: LazyLock<PanelFactory> = LazyLock::new(|| {
    PanelFactory::new(PanelPlacement::Bottom, |state| StockLintPanel {
        rows: rows(&mounted_batch(state).markers),
    })
});

pub(super) fn provide(field: StateFieldReader<BatchState>) -> Extension {
    SHOW_PANEL.from_field(field, |batch| batch.panel_open.then(|| LINT_PANEL.clone()))
}

/// The stock Diagnostics panel's stable ID in the view's bottom panel group.
pub fn lint_panel_id() -> PanelId {
    LINT_PANEL.id()
}

/// Borrow the current Diagnostics panel instance, if the view mounted it.
/// The host owns drawing, input, and focus.
pub fn get_lint_panel(view: &EditorView) -> Option<&StockLintPanel> {
    get_panel(view, &LINT_PANEL)
}

/// The stock Diagnostics panel registered in a lossless view.
pub struct StockLintPanel {
    rows: Vec<Arc<Diagnostic>>,
}

impl StockLintPanel {
    /// One row per diagnostic identity in stored marker layer order, after
    /// marker filtering. An empty slice represents "No diagnostics". Payloads
    /// keep their original offsets; use [`lint_panel_selection`] for the
    /// tracked range or [`select_panel_diagnostic`] to select and reveal a row.
    pub fn rows(&self) -> &[Arc<Diagnostic>] {
        &self.rows
    }
}

impl Panel for StockLintPanel {
    fn update(&mut self, update: &ViewUpdate) {
        let batch = mounted_batch(update.state());
        if !Arc::ptr_eq(&batch.markers, &mounted_batch(update.start_state()).markers) {
            self.rows = rows(&batch.markers);
        }
    }
}

fn mounted_batch(state: &EditorState) -> Arc<BatchState> {
    state
        .field(&BATCH)
        .expect("typed lint field")
        .expect("registered Diagnostics panel has lint state")
}

fn rows(markers: &RangeSet<DiagnosticMarker>) -> Vec<Arc<Diagnostic>> {
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    markers.between(0, markers.end(), |marker| {
        for diagnostic in marker.value.diagnostics() {
            if seen.insert(Arc::as_ptr(diagnostic)) {
                rows.push(diagnostic.clone());
            }
        }
        true
    });
    rows
}

pub(super) static TOGGLE_PANEL: LazyLock<StateEffectType<bool>> =
    LazyLock::new(StateEffectType::new);
pub(super) static SELECT_ROW: LazyLock<StateEffectType<PanelSelection>> =
    LazyLock::new(StateEffectType::new);

/// A row's diagnostic identity and current anchor and head in stored marker
/// order. The head can precede the anchor if mapping creates marker layers.
#[derive(Clone, Debug)]
pub struct PanelSelection {
    pub diagnostic: Arc<Diagnostic>,
    pub anchor: usize,
    pub head: usize,
}

/// Enable automatic panel opening on a nonempty publication. If enabled,
/// an empty publication or an edit that removes all markers closes the panel.
/// The input count is checked before marker filtering. Multiple auto-panel
/// inputs combine so that any `true` enables the behavior.
pub fn auto_panel(enabled: bool) -> Extension {
    Extension::group([super::extension(), CONFIG.of(Input::AutoPanel(enabled))])
}

/// Return whether the stock bottom panel is requested. Focus and rendering
/// are host operations, not state updates.
pub fn lint_panel_open(state: &EditorState) -> Result<bool, EditError> {
    Ok(state.field(&BATCH)?.is_some_and(|batch| batch.panel_open))
}

/// Plan opening the panel, installing lint state if needed. Return `None`
/// if already open. After the view adopts the state, the host can use
/// [`get_lint_panel`] to check whether it can focus the panel.
pub fn open_lint_panel(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    let batch = state.field(&BATCH)?;
    if batch.as_ref().is_some_and(|batch| batch.panel_open) {
        return Ok(None);
    }
    let mut plan = plan(state)?;
    plan.effects.push(TOGGLE_PANEL.of(true));
    if batch.is_none() {
        plan.effects.push(super::extension().append());
    }
    Ok(Some(plan))
}

/// Close the panel if open. The published diagnostics do not change.
pub fn close_lint_panel(state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
    if !lint_panel_open(state)? {
        return Ok(None);
    }
    let mut plan = plan(state)?;
    plan.effects.push(TOGGLE_PANEL.of(false));
    Ok(Some(plan))
}

/// Read the tracked row of the open panel. Changing the editor selection
/// alone does not change the tracked row.
pub fn lint_panel_selection(state: &EditorState) -> Result<Option<PanelSelection>, EditError> {
    Ok(state
        .field(&BATCH)?
        .filter(|batch| batch.panel_open)
        .and_then(|batch| batch.selected.clone()))
}

/// Select a current panel row by diagnostic identity, move the editor
/// selection, and request reveal. Ignore a closed panel or a stale row.
pub fn select_panel_diagnostic(
    state: &EditorState,
    diagnostic: &Arc<Diagnostic>,
) -> Result<Option<TransactionPlan>, EditError> {
    let Some(batch) = state.field(&BATCH)?.filter(|batch| {
        let mut live = false;
        if batch.panel_open
            && let Some(selected) = &batch.selected
        {
            batch.markers.between(0, batch.markers.end(), |marker| {
                live = marker
                    .value
                    .diagnostics()
                    .iter()
                    .any(|diagnostic| Arc::ptr_eq(diagnostic, &selected.diagnostic));
                !live
            });
        }
        live
    }) else {
        return Ok(None);
    };
    let Some(next) = find(&batch.markers, Some(diagnostic), 0) else {
        return Ok(None);
    };
    let mut plan = select(state, next.anchor..next.head)?;
    plan.effects.push(SELECT_ROW.of(next));
    Ok(Some(plan))
}

pub(super) fn find(
    set: &RangeSet<DiagnosticMarker>,
    wanted: Option<&Arc<Diagnostic>>,
    after: usize,
) -> Option<PanelSelection> {
    let mut selection = None;
    set.between(after, usize::MAX, |marker| {
        markers::collect_selection(&mut selection, marker, wanted)
    });
    selection.map(|(Range { start, end }, diagnostic)| PanelSelection {
        diagnostic,
        anchor: start,
        head: end,
    })
}
