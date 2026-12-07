use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fmt,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

use crate::{
    EditError, EditorState, Extension, PHRASES, PhraseMap, Transaction,
    view::{EditorView, ViewPlugin, ViewPluginType, ViewUpdate},
};

use super::super::{ACTION_BUTTON_INTERVAL, Diagnostic, LintState, select_diagnostic};

/// The identity of an option in a live Diagnostics panel. Use its display
/// form as an accessibility ID. Recreated options get new IDs.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct LintPanelRowId(u64);

impl LintPanelRowId {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(
            NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("lint panel row IDs exhausted"),
        )
    }
}

impl fmt::Display for LintPanelRowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cm-lint-option-{}", self.0)
    }
}

#[derive(Debug)]
pub enum LintPanelRowContent<D = Diagnostic, S = String> {
    Diagnostic(Arc<D>),
    /// The localized message of the nonselectable empty option. Its severity
    /// is info.
    Empty(S),
}

/// One Diagnostics listbox option in display order.
#[derive(Debug)]
pub struct LintPanelRow<D = Diagnostic, S = String> {
    pub id: LintPanelRowId,
    pub content: LintPanelRowContent<D, S>,
}

/// Render data for one open Diagnostics panel. Render the rows as options in
/// a focusable listbox. Only the active descendant has `aria-selected=true`.
/// The host still routes events and measures and draws the panel.
#[derive(Debug)]
pub struct LintPanelPresentation<D = Diagnostic, S = String> {
    /// Identity of the mounted listbox, not the panel registration. A change
    /// replaces the list control, including its platform focus and scroll state.
    pub instance: crate::view::panels::PanelId,
    pub list_label: S,
    pub close_label: S,
    pub rows: Vec<LintPanelRow<D, S>>,
    /// The selected option, independent of the editor selection.
    pub active_descendant: Option<LintPanelRowId>,
    /// After each view transition, use this request to bring the option into
    /// view within the list. If scrolling later, check that the option is still
    /// active. This does not ask the host to scroll the editor.
    pub reveal: Option<LintPanelRowId>,
}

/// Read the live Diagnostics panel's render data, or return `None` if it is
/// closed. The view updates the data after accepted transactions. Keep host
/// rows keyed by [`LintPanelRowId`], not by diagnostic values or list indices.
/// Close and reopen the panel to get new row IDs. Replacing the view state or
/// changing the resolved phrase maps also gives the open panel new row IDs.
pub fn lint_panel_presentation<M: Clone>(view: &EditorView<M>) -> Option<&LintPanelPresentation> {
    Some(&open_panel(view)?.data)
}

/// Build a transaction for a press or click on a live panel button. The host
/// prevents the default button action and supplies a monotonic event time.
/// Ignore repeat events on the same row and button less than 100 ms apart.
/// Suppressed events do not extend that interval. A retained row keeps its
/// timers; a recreated row starts with new buttons. Stale row IDs, empty
/// rows, and invalid action indices do not run actions.
///
/// The callback gets the first start and last end in current marker layer
/// order, not the full extent used by [`super::super::run_action`]. Apply the
/// result before handling the row click with [`plan_lint_panel_row_selection`].
pub fn plan_lint_panel_button<M: Clone>(
    view: &EditorView<M>,
    row: LintPanelRowId,
    index: usize,
    now: Instant,
) -> Result<Option<Transaction>, EditError> {
    let Some(panel) = open_panel(view) else {
        return Ok(None);
    };
    let Some((diagnostic, action)) = panel
        .data
        .diagnostic(row)
        .and_then(|diagnostic| Some((diagnostic, diagnostic.actions.get(index)?)))
    else {
        return Ok(None);
    };
    let button = (row, index);
    if panel
        .fired
        .borrow()
        .get(&button)
        .is_some_and(|last| now.saturating_duration_since(*last) < ACTION_BUTTON_INTERVAL)
    {
        return Ok(None);
    }
    let transaction = action.plan_at_marker_range(view.state(), diagnostic)?;
    panel.fired.borrow_mut().insert(button, now);
    Ok(transaction)
}

/// Select a live panel row and request editor scrolling. Call this for a row
/// click, not for a press. For a click on a button, call it after applying any
/// transaction from [`plan_lint_panel_button`], even if the button action was
/// suppressed. If the button action removed the row, the old ID is ignored.
/// The empty option and an open panel without an active row ignore clicks.
pub fn plan_lint_panel_row_selection<M: Clone>(
    view: &EditorView<M>,
    row: LintPanelRowId,
) -> Option<Transaction> {
    select_diagnostic(
        view.state(),
        lint_panel_presentation(view)?.diagnostic(row)?,
    )
}

fn open_panel<M: Clone>(view: &EditorView<M>) -> Option<&OpenPanel> {
    view.plugin(&PRESENTATION)?.0.as_ref()
}

static PRESENTATION: LazyLock<ViewPluginType<(), PresentationPlugin>> = LazyLock::new(|| {
    ViewPluginType::define(|state, &()| {
        let mut plugin = PresentationPlugin::default();
        plugin.sync(state);
        Ok(plugin)
    })
});

pub(super) fn extension() -> Extension {
    PRESENTATION.of(())
}

#[derive(Default)]
struct PresentationPlugin(Option<OpenPanel>);

struct OpenPanel {
    phrases: Arc<Vec<Arc<PhraseMap>>>,
    data: LintPanelPresentation,
    fired: RefCell<HashMap<(LintPanelRowId, usize), Instant>>,
}

impl PresentationPlugin {
    fn sync(&mut self, state: &EditorState) {
        let Some(lint) = LintState::get(state).filter(|lint| lint.panel_open()) else {
            self.0 = None;
            return;
        };
        let phrases = state.context().facet(&PHRASES).expect("valid phrase maps");
        if self
            .0
            .as_ref()
            .is_some_and(|open| !Arc::ptr_eq(&open.phrases, &phrases))
        {
            // Changing phrase maps recreates the view's panels in the pin.
            self.0 = None;
        }
        let open = self.0.get_or_insert_with(|| OpenPanel {
            phrases,
            data: LintPanelPresentation::new(
                state.phrase("Diagnostics", &[]),
                state.phrase("close", &[]),
            ),
            fired: RefCell::default(),
        });
        open.data.sync(
            &lint.panel_diagnostics(),
            lint.selected().map(|s| &s.diagnostic),
            || state.phrase("No diagnostics", &[]),
        );
        let fired = open.fired.get_mut();
        if !fired.is_empty() {
            let live: HashSet<_> = open.data.rows.iter().map(|row| row.id).collect();
            fired.retain(|(row, _), _| live.contains(row));
        }
    }
}

impl ViewPlugin for PresentationPlugin {
    fn update(&mut self, update: &ViewUpdate<'_>) {
        self.sync(update.state);
    }
}

impl<D, S> LintPanelPresentation<D, S> {
    pub(crate) fn new(list_label: S, close_label: S) -> Self {
        Self {
            instance: crate::view::panels::PanelId::new(),
            list_label,
            close_label,
            rows: Vec::new(),
            active_descendant: None,
            reveal: None,
        }
    }

    /// Resolve a mounted option. An empty or removed option has no diagnostic.
    pub fn diagnostic(&self, id: LintPanelRowId) -> Option<&Arc<D>> {
        let row = self.rows.iter().find(|row| row.id == id)?;
        match &row.content {
            LintPanelRowContent::Diagnostic(diagnostic) => Some(diagnostic),
            LintPanelRowContent::Empty(_) => None,
        }
    }

    /// Scroll only the list, after layout. Supply the option and list bounds in
    /// the same screen coordinates and the list's rendered-to-layout scale.
    /// A tall option reveals its top if above the list, otherwise its bottom.
    /// Ignore a delayed measurement for an option which is no longer active.
    pub fn scroll_delta(
        &self,
        id: LintPanelRowId,
        option: std::ops::Range<f64>,
        list: std::ops::Range<f64>,
        scale: f64,
    ) -> f64 {
        if self.active_descendant != Some(id) || !(scale.is_finite() && scale > 0.) {
            return 0.;
        }
        if option.start < list.start {
            (option.start - list.start) / scale
        } else if option.end > list.end {
            (option.end - list.end) / scale
        } else {
            0.
        }
    }

    pub(crate) fn sync(
        &mut self,
        diagnostics: &[Arc<D>],
        selected: Option<&Arc<D>>,
        empty: impl FnOnce() -> S,
    ) {
        if diagnostics.is_empty() {
            if !matches!(
                self.rows.first().map(|row| &row.content),
                Some(LintPanelRowContent::Empty(_))
            ) {
                self.rows = vec![LintPanelRow {
                    id: LintPanelRowId::new(),
                    content: LintPanelRowContent::Empty(empty()),
                }];
            }
        } else {
            let previous: HashMap<_, _> = self
                .rows
                .iter()
                .enumerate()
                .filter_map(|(index, row)| {
                    let LintPanelRowContent::Diagnostic(diagnostic) = &row.content else {
                        return None;
                    };
                    Some((Arc::as_ptr(diagnostic), (index, row.id)))
                })
                .collect();
            let mut scan = 0;
            self.rows = diagnostics
                .iter()
                .map(|diagnostic| {
                    // The pin reuses a row by scanning forward. To reuse a later
                    // row it removes any earlier rows that it skipped.
                    let id = match previous.get(&Arc::as_ptr(diagnostic)) {
                        Some(&(index, id)) if index >= scan => {
                            scan = index + 1;
                            id
                        }
                        _ => LintPanelRowId::new(),
                    };
                    LintPanelRow {
                        id,
                        content: LintPanelRowContent::Diagnostic(diagnostic.clone()),
                    }
                })
                .collect();
        }
        self.sync_selection(selected);
    }

    pub(crate) fn sync_selection(&mut self, selected: Option<&Arc<D>>) {
        let next = selected.and_then(|d| {
            self.rows.iter().find_map(|row| match &row.content {
                LintPanelRowContent::Diagnostic(option) if Arc::ptr_eq(d, option) => Some(row.id),
                _ => None,
            })
        });
        self.reveal = next.filter(|id| Some(*id) != self.active_descendant);
        self.active_descendant = next;
    }
}
