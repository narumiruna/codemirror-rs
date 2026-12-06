//! Native diagnostic state adapted from `@codemirror/lint` 6.9.8.
//!
//! Positions are UTF-8 byte offsets into [`crate::Text`]. Native publications
//! skip invalid diagnostic ranges. To import whole-document CodeMirror ranges
//! in UTF-16 code units, use [`import_utf16_diagnostics`]. For a lossless
//! UTF-16 editor state, use the separate opt-in [`utf16`] point publication.
//! Gutter grouping, mark classification, and tooltip
//! dismissal use the recorded line breaks of structured text. This includes
//! text created by parsing a custom separator. Embedded CR and LF are content.
//! For raw text, lint treats LF, CRLF, and lone CR as line breaks by default
//! without changing the stored bytes. An explicit LF, CR, or CRLF separator
//! limits breaks to that sequence. Other explicit separators use native LF
//! and CRLF boundaries in raw text. By default, a tooltip closes on edits
//! from the anchor line's start through the later of the line end and the
//! tooltip end.
//! Native range layers can differ from CodeMirror's. The host drives the clock
//! and executes provider futures.
//!
//! This module plans body decorations and stores panel and gutter state. The
//! native view registers the Diagnostics panel and projects its retained rows,
//! accessibility labels, active option, and reveal request. Action planners
//! resolve current marker ranges and debounce presses and clicks on retained
//! buttons. The host draws, measures, and scrolls the list, routes input and
//! focus, and applies planned transactions.
//! See `docs/licenses/codemirror-lint.txt` for the upstream MIT notice.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fmt,
    ops::Range,
    sync::{Arc, LazyLock},
    time::Duration,
};

use crate::{
    Assoc, ConfigurationError, EditError, EditorSelection, EditorState, Extension, Facet,
    LINE_SEPARATOR, MapMode, RangeSet, StateContext, StateEffect, StateEffectType, StateField,
    StateFieldOptions, StateUpdate, Text, Transaction,
    line_projection::{logical_editor_line_view, splits_crlf},
    view::decorations::DecorationSet,
};

mod action_events;
mod batch_results;
mod debounce;
mod gutter;
mod import;
mod markers;
mod panel;
mod providers;
mod scheduler;
mod tooltip;
pub mod utf16;

pub use gutter::{
    ActiveLintGutterTooltip, LintGutterConfig, LintGutterMarker, LintGutterTooltip,
    LintGutterTooltipContent, LintGutterTooltipPlan, active_lint_gutter_tooltip,
    capture_lint_gutter_tooltip, capture_lint_gutter_tooltip_at, close_lint_gutter_tooltip,
    gutter_marker_list_filter, gutter_tooltip_list_filter, lint_gutter, lint_gutter_markers,
    lint_gutter_tooltip, lint_gutter_tooltip_at, lint_gutter_widget_marker,
    open_lint_gutter_tooltip, plan_lint_gutter_tooltip, plan_lint_gutter_tooltip_at,
};
use import::{IMPORT_DIAGNOSTICS, ImportedRange};
pub use import::{Utf16Diagnostic, import_utf16_diagnostics};
pub use markers::{DiagnosticMarker, lint_diagnostic_decorations};
pub use panel::{
    LintCommand, LintPanelKeyAction, LintPanelPresentation, LintPanelRow, LintPanelRowContent,
    LintPanelRowId, close_lint_panel, lint_keymap, lint_panel_action_keys, lint_panel_active_mark,
    lint_panel_id, lint_panel_key_action, lint_panel_legacy_key_action, lint_panel_presentation,
    open_lint_panel, plan_lint_panel_button, plan_lint_panel_row_selection,
};
pub use providers::{
    DiagnosticFilter, LintBatch, LintConfig, LintConfiguration, LintFuture, LintResult,
    LintSession, LintSource, NeedsRefresh, force_linting, linter,
};
pub use scheduler::{DEFAULT_LINT_DELAY, LintRun, LintScheduler};
use scheduler::{DOCUMENT_VERSION, PublicationScope};
pub use tooltip::{
    LintTooltip, LintTooltipHide, LintTooltipPlan, filter_tooltip_diagnostics, lint_hover_tooltip,
    lint_tooltip_at, plan_lint_navigation_hover, plan_lint_tooltip_at, tooltip_list_filter,
};

/// Diagnostic priority, from lowest to highest.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Severity {
    Hint,
    Info,
    Warning,
    Error,
}

/// A diagnostic and its metadata. `range` is the original source range.
#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub range: Range<usize>,
    pub severity: Severity,
    pub message: String,
    pub source: Option<String>,
    pub mark_class: Option<String>,
    pub actions: Vec<Action>,
    imported: Option<ImportedRange>,
}

impl Diagnostic {
    pub fn new(range: Range<usize>, severity: Severity, message: impl Into<String>) -> Self {
        Self {
            range,
            severity,
            message: message.into(),
            source: None,
            mark_class: None,
            actions: Vec::new(),
            imported: None,
        }
    }

    /// The original, unclipped CodeMirror unit range, if imported via
    /// [`import_utf16_diagnostics`]. It does not change as markers map or
    /// when a filter changes the byte range.
    pub fn source_utf16_range(&self) -> Option<Range<usize>> {
        self.imported.as_ref().map(|range| range.units.clone())
    }
}

type ActionFn = dyn Fn(&EditorState, Range<usize>) -> Result<Transaction, EditError> + Send + Sync;
const ACTION_BUTTON_INTERVAL: Duration = Duration::from_millis(100);

/// A named action that builds a transaction from the diagnostic's current range.
#[derive(Clone)]
pub struct Action {
    pub name: String,
    pub mark_class: Option<String>,
    apply: Arc<ActionFn>,
}

impl Action {
    pub fn new(
        name: impl Into<String>,
        apply: impl Fn(&EditorState, Range<usize>) -> Result<Transaction, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            mark_class: None,
            apply: Arc::new(apply),
        }
    }

    fn plan_at_marker_range(
        &self,
        state: &EditorState,
        diagnostic: &Arc<Diagnostic>,
    ) -> Result<Option<Transaction>, EditError> {
        LintState::get(state)
            .and_then(|lint| markers::find_selection(lint.markers(), Some(diagnostic), 0))
            .map(|found| (self.apply)(state, found.range))
            .transpose()
    }
}

impl fmt::Debug for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Action")
            .field("name", &self.name)
            .field("mark_class", &self.mark_class)
            .finish_non_exhaustive()
    }
}

/// A diagnostic and its current range. Keep the `Arc` to identify the same
/// diagnostic after edits or across cumulative [`LintBatch`] publications.
#[derive(Clone, Debug)]
pub struct LocatedDiagnostic {
    pub range: Range<usize>,
    pub diagnostic: Arc<Diagnostic>,
}

/// Diagnostic state for one editor snapshot.
#[derive(Clone, Debug)]
pub struct LintState {
    markers: Arc<RangeSet<DiagnosticMarker>>,
    // Map the render set as well, so a snapshot keeps its decoration identities and layers.
    decorations: Arc<DecorationSet<&'static str>>,
    selected: Option<LocatedDiagnostic>,
    panel_open: bool,
}

impl LintState {
    /// Read lint state, or return `None` if [`extension`] is not enabled.
    /// The snapshot keeps its identity across unrelated transactions, including
    /// document edits when there are no body markers. A diagnostic publication,
    /// an edit with body markers, or a panel change replaces the snapshot.
    pub fn get(state: &EditorState) -> Option<Arc<Self>> {
        state
            .context()
            .field(&LINT_STATE)
            .expect("valid lint field")
    }

    /// Get the native marker segments, ordered by position and side.
    pub fn markers(&self) -> &RangeSet<DiagnosticMarker> {
        &self.markers
    }

    /// Get the tracked panel selection, independently of the editor selection.
    /// Its range follows stored marker order. It can be shorter than the full
    /// mapped diagnostic range used by [`run_action`]. A publication before
    /// a selection effect can leave the tracked diagnostic without a live row.
    pub fn selected(&self) -> Option<&LocatedDiagnostic> {
        self.selected.as_ref()
    }

    fn selected_panel_diagnostic(&self) -> Option<&Arc<Diagnostic>> {
        let selected = &self.selected()?.diagnostic;
        let mut live = false;
        self.markers.between(0, self.markers.end(), |marker| {
            live = marker
                .value
                .diagnostics()
                .iter()
                .any(|diagnostic| Arc::ptr_eq(diagnostic, selected));
            !live
        });
        live.then_some(selected)
    }

    pub fn panel_open(&self) -> bool {
        self.panel_open
    }

    /// Get one panel row per diagnostic, in the order of the stored marker layers.
    /// An edit can leave a point in a later layer even after it stops overlapping
    /// an earlier layer. Use [`select_diagnostic`] to move to one of these entries.
    /// For retained row IDs and the empty option in a view, use
    /// [`lint_panel_presentation`].
    pub fn panel_diagnostics(&self) -> Vec<Arc<Diagnostic>> {
        let mut seen = HashSet::new();
        let mut rows = Vec::new();
        self.markers.between(0, self.markers.end(), |marker| {
            for diagnostic in marker.value.diagnostics() {
                if seen.insert(Arc::as_ptr(diagnostic)) {
                    rows.push(diagnostic.clone());
                }
            }
            true
        });
        rows
    }

    fn replace(
        &mut self,
        publication: PublishedDiagnostics<'_>,
        state: &StateContext<'_>,
        configs: &[Arc<providers::LintInput>],
    ) -> Result<(), crate::ConfigurationError> {
        if matches!(publication.scope, PublicationScope::Discard) {
            self.markers = Arc::new(RangeSet::empty());
            self.decorations = Arc::new(DecorationSet::empty());
            self.selected = None;
            return Ok(());
        }
        let mut list_filters = providers::combine_callbacks(
            configs
                .iter()
                .filter_map(|input| input.config.marker_filter.as_ref()),
        );
        let mut diagnostics = if let Some(first) = list_filters.next() {
            let mut filtered = first(publication.diagnostics.to_values(), state);
            for filter in list_filters {
                filtered = filter(filtered, state);
            }
            Cow::Owned(filtered.into_iter().map(Arc::new).collect())
        } else {
            publication.diagnostics.shared()
        };
        for filter in state.facet(&MARKER_LIST_FILTERS)?.iter() {
            diagnostics = Cow::Owned(filter(diagnostics.into_owned(), state));
        }
        let filters = state.facet(&MARKER_FILTERS)?;
        let text = state.text();
        let lines = lint_lines(state)?;
        let line_separator = state.facet(&LINE_SEPARATOR)?;
        self.markers = Arc::new(markers::build(
            &lines,
            line_separator.as_deref(),
            diagnostics.iter().filter(|d| {
                publication.scope.accepts(&d.range)
                    && text.is_valid_range(d.range.clone())
                    && filters.iter().all(|keep| keep(d, state))
            }),
            publication.imported,
        ));
        self.decorations = Arc::new(markers::decoration_set(text, &self.markers));
        self.selected = markers::find_panel_selection(&self.markers, None, 0);
        Ok(())
    }

    fn update(self: &Arc<Self>, update: &StateUpdate<'_>) -> Result<Arc<Self>, ConfigurationError> {
        let configs = update.state().facet(&providers::LINTERS)?;
        let auto_panel = configs.iter().any(|input| input.config.auto_panel);
        let mut next = self.clone();
        if !update.changes().is_empty() && !self.markers.is_empty() {
            let next = Arc::make_mut(&mut next);
            let changes = update.transaction().changes();
            next.markers = Arc::new(self.markers.map(changes));
            next.decorations = Arc::new(self.decorations.map(changes));
            if let Some(selected) = &self.selected {
                let after =
                    update
                        .changes()
                        .map_pos(selected.range.start, Assoc::After, MapMode::Simple);
                next.selected = after.and_then(|after| {
                    markers::find_panel_selection(&next.markers, Some(&selected.diagnostic), after)
                        .or_else(|| markers::find_panel_selection(&next.markers, None, after))
                });
            }
            if auto_panel && next.markers.is_empty() {
                next.panel_open = false;
            }
        }
        let direct = update.state().field(&DIRECT_PUBLICATIONS)?;
        for (index, effect) in update.transaction().effects().iter().enumerate() {
            let shared = direct
                .as_ref()
                .and_then(|rows| rows.get(&index))
                .map(Vec::as_slice);
            if let Some(publication) = published_diagnostics(effect, update, shared) {
                let next = Arc::make_mut(&mut next);
                if auto_panel {
                    next.panel_open = !publication.diagnostics.is_empty();
                }
                next.replace(publication, update.state(), &configs)?;
            } else if let Some(open) = effect.get(&panel::TOGGLE_PANEL) {
                Arc::make_mut(&mut next).panel_open = *open;
            } else if let Some(selected) = effect.get(&MOVE_PANEL_SELECTION) {
                let text = update.state().text();
                if text.is_char_boundary(selected.range.start)
                    && text.is_char_boundary(selected.range.end)
                {
                    Arc::make_mut(&mut next).selected = Some(selected.clone());
                }
            }
        }
        Ok(next)
    }
}

static LINT_STATE: LazyLock<StateField<LintState>> = LazyLock::new(|| {
    StateField::define_shared(
        |_| {
            Ok(Arc::new(LintState {
                markers: Arc::new(RangeSet::empty()),
                decorations: Arc::new(DecorationSet::empty()),
                selected: None,
                panel_open: false,
            }))
        },
        LintState::update,
        StateFieldOptions::default().provide(panel::provide),
    )
});
static SET_DIAGNOSTICS: LazyLock<StateEffectType<Vec<Diagnostic>>> =
    LazyLock::new(StateEffectType::new);
static SET_SHARED_DIAGNOSTICS: LazyLock<StateEffectType<Vec<Arc<Diagnostic>>>> =
    LazyLock::new(StateEffectType::new);
static MOVE_PANEL_SELECTION: LazyLock<StateEffectType<LocatedDiagnostic>> =
    LazyLock::new(StateEffectType::new);
type MarkerFilter = Arc<dyn Fn(&Diagnostic, &StateContext<'_>) -> bool + Send + Sync>;
static MARKER_FILTERS: LazyLock<Facet<MarkerFilter, Vec<MarkerFilter>>> =
    LazyLock::new(Facet::collect);
type DiagnosticListFilter =
    Arc<dyn Fn(Vec<Arc<Diagnostic>>, &StateContext<'_>) -> Vec<Arc<Diagnostic>> + Send + Sync>;
static MARKER_LIST_FILTERS: LazyLock<Facet<DiagnosticListFilter, Vec<DiagnosticListFilter>>> =
    LazyLock::new(Facet::collect);

/// Install lint state and its hover source without configuring or running a
/// provider. A host resolves and draws hover content.
pub fn extension() -> Extension {
    Extension::group([
        LINT_STATE.extension(),
        DOCUMENT_VERSION.extension(),
        lint_hover_tooltip().extension(),
    ])
}

fn lint_lines<'a>(state: &'a StateContext<'_>) -> Result<Cow<'a, Text>, ConfigurationError> {
    let text = state.text();
    Ok(logical_editor_line_view(state)?.map_or(Cow::Borrowed(text), Cow::Owned))
}

fn lint_line_at(text: &Text, separator: Option<&str>, position: usize) -> Option<Range<usize>> {
    if text.has_explicit_lines() {
        return Some(text.line_at(position)?.range);
    }
    if let Some(separator @ ("\r" | "\r\n")) = separator {
        let source = text.as_str();
        if !source.is_char_boundary(position) {
            return None;
        }
        // Both bytes of a configured CRLF belong to the preceding line.
        let position = position - usize::from(separator == "\r\n" && splits_crlf(source, position));
        let (before, after) = source.split_at(position);
        let from = before.rfind(separator).map_or(0, |at| at + separator.len());
        let to = after
            .find(separator)
            .map_or(source.len(), |at| position + at);
        return Some(from..to);
    }
    let mut range = text.line_at(position)?.range;
    if separator == Some("\n") && text.slice(range.end..range.end + 2) == Some("\r\n") {
        // The native line excludes both bytes, but explicit LF makes CR content.
        range.end += 1;
    }
    Some(range)
}

/// Add a predicate that determines which valid diagnostics produce markers.
/// All installed predicates must accept a diagnostic. They run only on a new
/// publication. Do not read lint state from within a predicate.
pub fn marker_filter(
    keep: impl Fn(&Diagnostic, &StateContext<'_>) -> bool + Send + Sync + 'static,
) -> Extension {
    MARKER_FILTERS.of(Arc::new(keep))
}

/// Filter or reorder a new publication's body diagnostic list. Return the
/// input `Arc`s unchanged to retain their panel row and action identities
/// across cumulative publications. Return new `Arc`s to replace entries.
/// Filters run in extension order after [`LintConfig::marker_filter`] and
/// before byte range validation and [`marker_filter`] predicates. An
/// [`import_utf16_diagnostics`] publication supplies checked, clipped byte
/// ranges to both kinds of filter. They do not affect the gutter. Do not read
/// lint state from within a filter.
pub fn marker_list_filter(
    filter: impl Fn(Vec<Arc<Diagnostic>>, &StateContext<'_>) -> Vec<Arc<Diagnostic>>
    + Send
    + Sync
    + 'static,
) -> Extension {
    MARKER_LIST_FILTERS.of(Arc::new(filter))
}

/// Replace the current diagnostics. Ranges are measured in the transaction's
/// resulting text. Invalid ranges are skipped rather than clipped. Like the
/// upstream effect, this effect does not rebase its payload when mapped.
pub fn set_diagnostics_effect() -> &'static StateEffectType<Vec<Diagnostic>> {
    &SET_DIAGNOSTICS
}

/// Build a replacement transaction for an editor with [`extension`] enabled.
pub fn set_diagnostics(diagnostics: Vec<Diagnostic>) -> Transaction {
    Transaction::default().with_effects([set_diagnostics_effect().of(diagnostics)])
}

/// Build a replacement transaction that also installs lint state if needed.
/// This is the state-aware form of [`set_diagnostics`].
pub fn set_diagnostics_for(state: &EditorState, diagnostics: Vec<Diagnostic>) -> Transaction {
    enable_lint(state, set_diagnostics(diagnostics))
}

/// Replace the current diagnostics with caller-owned identities. Use the same
/// `Arc` in later publications to retain panel rows and keep existing action
/// handles live. Value-list filters can still replace those identities.
/// Like [`set_diagnostics_effect`], this effect does not rebase its ranges.
/// Use [`set_shared_diagnostics_for`] to install lint state on publication.
pub fn set_shared_diagnostics_effect() -> &'static StateEffectType<Vec<Arc<Diagnostic>>> {
    &SET_SHARED_DIAGNOSTICS
}

/// Publish shared diagnostics and install lint state if needed. Ranges refer
/// to the resulting text. Use fresh `Arc`s when replacing diagnostic values.
pub fn set_shared_diagnostics_for(
    state: &EditorState,
    diagnostics: Vec<Arc<Diagnostic>>,
) -> Transaction {
    enable_lint(
        state,
        Transaction::default().with_effects([set_shared_diagnostics_effect().of(diagnostics)]),
    )
}

/// Clear all current diagnostics, without cancelling pending provider work.
pub fn clear_diagnostics(state: &EditorState) -> Transaction {
    set_diagnostics_for(state, Vec::new())
}

fn enable_lint(state: &EditorState, transaction: Transaction) -> Transaction {
    if LintState::get(state).is_some() {
        transaction
    } else {
        transaction.with_effects([extension().append()])
    }
}

// The public effect carries values. When the gutter is installed, allocate their
// identities once per effect occurrence in this update, for both marker layers.
// Reapplying even the same effect in a later transaction creates new identities.
type DirectPublications = HashMap<usize, Vec<Arc<Diagnostic>>>;
static DIRECT_PUBLICATIONS: LazyLock<StateField<DirectPublications>> = LazyLock::new(|| {
    StateField::new(
        |_| Ok(HashMap::new()),
        |_, update| {
            Ok(update
                .transaction()
                .effects()
                .iter()
                .enumerate()
                .filter_map(|(index, effect)| {
                    let values = effect.get(&SET_DIAGNOSTICS)?;
                    Some((index, values.iter().cloned().map(Arc::new).collect()))
                })
                .collect())
        },
    )
});

enum DiagnosticList<'a> {
    Values(&'a [Diagnostic]),
    Shared(&'a [Arc<Diagnostic>]),
}

impl DiagnosticList<'_> {
    fn is_empty(&self) -> bool {
        match self {
            Self::Values(values) => values.is_empty(),
            Self::Shared(shared) => shared.is_empty(),
        }
    }

    fn to_values(&self) -> Vec<Diagnostic> {
        match self {
            Self::Values(values) => values.to_vec(),
            Self::Shared(shared) => shared.iter().map(|d| d.as_ref().clone()).collect(),
        }
    }

    fn shared(&self) -> Cow<'_, [Arc<Diagnostic>]> {
        match self {
            Self::Values(values) => Cow::Owned(values.iter().cloned().map(Arc::new).collect()),
            Self::Shared(shared) => Cow::Borrowed(shared),
        }
    }
}

struct PublishedDiagnostics<'a> {
    diagnostics: DiagnosticList<'a>,
    scope: &'a PublicationScope,
    imported: bool,
}

fn published_diagnostics<'a>(
    effect: &'a StateEffect,
    update: &StateUpdate<'_>,
    shared: Option<&'a [Arc<Diagnostic>]>,
) -> Option<PublishedDiagnostics<'a>> {
    if let Some(diagnostics) = effect.get(&SET_DIAGNOSTICS) {
        return Some(PublishedDiagnostics {
            diagnostics: shared.map_or(DiagnosticList::Values(diagnostics), DiagnosticList::Shared),
            scope: &PublicationScope::Document,
            imported: false,
        });
    }
    if let Some(diagnostics) = effect.get(&SET_SHARED_DIAGNOSTICS) {
        return Some(PublishedDiagnostics {
            diagnostics: DiagnosticList::Shared(diagnostics),
            scope: &PublicationScope::Document,
            imported: false,
        });
    }
    if let Some(import) = effect.get(&IMPORT_DIAGNOSTICS) {
        return (update.changes().is_empty() && update.start().text() == &import.text).then_some(
            PublishedDiagnostics {
                diagnostics: DiagnosticList::Shared(&import.diagnostics),
                scope: &PublicationScope::Document,
                imported: true,
            },
        );
    }
    let result = effect.get(&scheduler::PUBLISH_DIAGNOSTICS)?;
    if !update.changes().is_empty() {
        return None;
    }
    let version = update
        .start()
        .field(&DOCUMENT_VERSION)
        .expect("valid lint document version")?;
    Arc::ptr_eq(&version, &result.version).then_some(PublishedDiagnostics {
        diagnostics: DiagnosticList::Shared(&result.diagnostics),
        scope: &result.scope,
        imported: false,
    })
}

/// Count the active marker segments, as upstream does. Overlap can split one
/// diagnostic into multiple segments or combine multiple diagnostics in one.
pub fn diagnostic_count(state: &EditorState) -> usize {
    LintState::get(state).map_or(0, |lint| lint.markers.len())
}

/// Visit the marked diagnostics with their current ranges.
pub fn for_each_diagnostic(state: &EditorState, visit: impl FnMut(LocatedDiagnostic)) {
    if let Some(lint) = LintState::get(state) {
        markers::for_each(&lint.markers, visit);
    }
}

/// Select the next diagnostic in stored marker layer order and request scrolling.
/// The last matching marker sets the selection head, which can be before the
/// anchor. Wrap at the end unless the destination is the current range.
/// After applying it, call [`plan_lint_navigation_hover`] to show a locked hover.
pub fn next_diagnostic(state: &EditorState) -> Option<Transaction> {
    let lint = LintState::get(state)?;
    let selection = state.selection().main().range();
    let range = markers::find_next(&lint.markers, selection.end.saturating_add(1))
        .or_else(|| markers::find_next(&lint.markers, 0).filter(|range| *range != selection))?;
    Some(selection_transaction(range))
}

/// Select the previous marker segment and request scrolling. Wrap at the start.
/// After applying it, call [`plan_lint_navigation_hover`] to show a locked hover.
pub fn previous_diagnostic(state: &EditorState) -> Option<Transaction> {
    let lint = LintState::get(state)?;
    let selection = state.selection().main().range();
    let mut previous = None;
    let mut last = None;
    lint.markers.between(0, state.text().len(), |marker| {
        if marker.to < selection.end
            && previous.is_none_or(|from: (usize, usize)| from.0 < marker.from)
        {
            previous = Some((marker.from, marker.to));
        }
        if last.is_none_or(|from: (usize, usize)| from.0 < marker.from) {
            last = Some((marker.from, marker.to));
        }
        true
    });
    let (from, to) = previous.or_else(|| last.filter(|(from, _)| *from != selection.start))?;
    Some(selection_transaction(from..to))
}

/// Select a lint-list entry, move the editor selection, and request scrolling.
/// Use the first start and last end of its matching markers in stored layer
/// order. If the end precedes the start, place a caret at the start instead.
/// Return `None` if the diagnostic is no longer active. An open panel with no
/// selected row also ignores selection requests, even if other rows remain.
/// The selection effect stores the planned range and applies in effect order.
/// Ignore a captured range with an invalid byte boundary in the result.
pub fn select_diagnostic(state: &EditorState, diagnostic: &Arc<Diagnostic>) -> Option<Transaction> {
    let lint = LintState::get(state)?;
    if lint.panel_open() && lint.selected_panel_diagnostic().is_none() {
        return None;
    }
    let found = markers::find_panel_selection(&lint.markers, Some(diagnostic), 0)?;
    Some(selection_transaction(found.range.clone()).with_effects([MOVE_PANEL_SELECTION.of(found)]))
}

/// Build a transaction for an action using the full mapped range of the diagnostic's markers.
/// Return `None` if the diagnostic is no longer active or the index is invalid.
pub fn run_action(
    state: &EditorState,
    diagnostic: &Arc<Diagnostic>,
    index: usize,
) -> Result<Option<Transaction>, EditError> {
    let Some((action, lint)) = diagnostic.actions.get(index).zip(LintState::get(state)) else {
        return Ok(None);
    };
    markers::full_range(&lint.markers, diagnostic)
        .map(|range| (action.apply)(state, range))
        .transpose()
}

fn selection_transaction(range: Range<usize>) -> Transaction {
    Transaction::default()
        .with_selection(EditorSelection::single(range.start, range.end))
        .with_scroll_into_view()
}
