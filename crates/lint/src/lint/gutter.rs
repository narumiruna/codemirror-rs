use std::{
    collections::BTreeMap,
    ops::Range,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

use crate::{
    Assoc, ConfigurationError, EditError, EditorState, Extension, Facet, LINE_SEPARATOR, MapMode,
    RangeSet, RangeSetBuilder, RangeValue, StateContext, StateEffectType, StateField, StateUpdate,
    Transaction,
    view::gutters::{GutterConfig, GutterMarker, GutterWidget, gutter_with_widget_marker},
};

use super::{
    DIRECT_PUBLICATIONS, Diagnostic, DiagnosticFilter, DiagnosticListFilter, PublicationScope,
    Severity, lint_line_at, lint_lines, published_diagnostics,
    tooltip::{TooltipActions, TooltipRows, should_hide},
};

#[derive(Clone, Default)]
pub struct LintGutterConfig {
    /// Filter published diagnostics before grouping them by line. This is
    /// independent of filters on document markers. Filtered rows do not bind
    /// actions. Use [`gutter_marker_list_filter`] to retain identities.
    pub marker_filter: Option<DiagnosticFilter>,
    /// Filter the hover list without changing the line marker or its severity.
    /// The result is display-only, even if the filter returns the same values.
    /// Use [`gutter_tooltip_list_filter`] instead to retain identities. A host
    /// captures the filtered rows when it creates a rendered marker.
    pub tooltip_filter: Option<DiagnosticFilter>,
    /// Delay before opening a gutter tooltip. The default is 300 ms.
    pub hover_time: Option<Duration>,
}

/// A marker at the start of a line, with the diagnostics in publication order.
#[derive(Clone, Debug)]
pub struct LintGutterMarker {
    diagnostics: Arc<[Diagnostic]>,
    source: Option<Arc<[Arc<Diagnostic>]>>,
}

impl LintGutterMarker {
    fn new(diagnostics: Vec<Diagnostic>, source: Vec<Arc<Diagnostic>>) -> Self {
        // Bind only a complete list of identities in the same order as the display rows.
        let source = (diagnostics.len() == source.len()).then(|| source.into());
        Self {
            diagnostics: diagnostics.into(),
            source,
        }
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn severity(&self) -> Severity {
        self.diagnostics
            .iter()
            .map(|d| d.severity)
            .max()
            .expect("nonempty line")
    }

    fn display_marker(&self) -> GutterMarker {
        let class = match self.severity() {
            Severity::Error => "cm-lint-marker cm-lint-marker-error",
            Severity::Warning => "cm-lint-marker cm-lint-marker-warning",
            Severity::Info => "cm-lint-marker cm-lint-marker-info",
            Severity::Hint => "cm-lint-marker cm-lint-marker-hint",
        };
        GutterMarker::class(class)
    }
}

impl RangeValue for LintGutterMarker {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.diagnostics, &other.diagnostics)
    }

    fn start_side(&self) -> i32 {
        -1
    }

    fn end_side(&self) -> i32 {
        -1
    }

    fn is_point(&self) -> bool {
        true
    }

    fn map_mode(&self) -> MapMode {
        MapMode::TrackBefore
    }
}

type GutterOptions = Result<LintGutterConfig, ConfigurationError>;
static CONFIG: LazyLock<Facet<LintGutterConfig, GutterOptions>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&LintGutterConfig]| {
        fn one_value<T>(
            mut values: impl Iterator<Item = T>,
            equal: impl Fn(&T, &T) -> bool,
        ) -> Result<Option<T>, ConfigurationError> {
            let first = values.next();
            if first
                .as_ref()
                .is_some_and(|first| values.any(|value| !equal(first, &value)))
            {
                return Err(ConfigurationError::InvalidFieldData);
            }
            Ok(first)
        }
        Ok(LintGutterConfig {
            marker_filter: one_value(
                inputs
                    .iter()
                    .filter_map(|input| input.marker_filter.clone()),
                Arc::ptr_eq,
            )?,
            tooltip_filter: one_value(
                inputs
                    .iter()
                    .filter_map(|input| input.tooltip_filter.clone()),
                Arc::ptr_eq,
            )?,
            hover_time: one_value(
                inputs.iter().filter_map(|input| input.hover_time),
                PartialEq::eq,
            )?,
        })
    })
});

static GUTTER_MARKER_LIST_FILTERS: LazyLock<
    Facet<DiagnosticListFilter, Vec<DiagnosticListFilter>>,
> = LazyLock::new(Facet::collect);

/// Filter or reorder diagnostics before grouping them by line. Filters run
/// in extension order after [`LintGutterConfig::marker_filter`]. The gutter
/// keeps the `Arc`s returned by these filters, so its actions can find the
/// same diagnostics in the body markers. If a value marker filter ran,
/// the filtered rows are display-only. Body markers are not changed.
/// This extension does not install the gutter. Do not read gutter markers
/// from within a filter.
pub fn gutter_marker_list_filter(
    filter: impl Fn(Vec<Arc<Diagnostic>>, &StateContext<'_>) -> Vec<Arc<Diagnostic>>
    + Send
    + Sync
    + 'static,
) -> Extension {
    GUTTER_MARKER_LIST_FILTERS.of(Arc::new(filter))
}

type GutterMarkers = Arc<RangeSet<LintGutterMarker>>;
static GUTTER: LazyLock<StateField<GutterMarkers>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            state
                .facet(&CONFIG)?
                .as_ref()
                .as_ref()
                .map_err(|err| *err)?;
            Ok(Arc::new(RangeSet::empty()))
        },
        update_markers,
    )
});

fn update_markers(
    previous: &GutterMarkers,
    update: &StateUpdate<'_>,
) -> Result<GutterMarkers, ConfigurationError> {
    let state = update.state();
    let config = state.facet(&CONFIG)?;
    let value_filter = &config.as_ref().as_ref().map_err(|err| *err)?.marker_filter;
    let list_filters = state.facet(&GUTTER_MARKER_LIST_FILTERS)?;
    let direct = state.field(&DIRECT_PUBLICATIONS)?;
    let mut diagnostics = None;
    for (index, effect) in update.transaction().effects().iter().enumerate() {
        let shared = direct
            .as_ref()
            .and_then(|rows| rows.get(&index))
            .map(Vec::as_slice);
        let Some(published) = published_diagnostics(effect, update, shared) else {
            continue;
        };
        let rows = if matches!(published.scope, PublicationScope::Discard) {
            Vec::new()
        } else {
            let input = match value_filter {
                Some(filter) => filter(published.diagnostics.to_values(), state)
                    .into_iter()
                    .map(Arc::new)
                    .collect(),
                None => published.diagnostics.shared().into_owned(),
            };
            list_filters
                .iter()
                .fold(input, |rows, filter| filter(rows, state))
        };
        diagnostics = Some((rows, published.scope));
    }
    let Some((diagnostics, scope)) = diagnostics else {
        return Ok(if update.changes().is_empty() {
            previous.clone()
        } else {
            Arc::new(previous.map(update.transaction().changes()))
        });
    };
    let text = lint_lines(state)?;
    let separator = state.facet(&LINE_SEPARATOR)?;
    let mut lines: BTreeMap<_, (Vec<_>, Vec<_>)> = BTreeMap::new();
    for diagnostic in diagnostics {
        if scope.accepts(&diagnostic.range) && text.is_valid_range(diagnostic.range.clone()) {
            let line = lint_line_at(&text, separator.as_deref(), diagnostic.range.start)
                .expect("valid start");
            let (values, identities) = lines.entry(line.start).or_default();
            if value_filter.is_some() {
                values.push(Arc::unwrap_or_clone(diagnostic));
            } else {
                values.push(diagnostic.as_ref().clone());
                identities.push(diagnostic);
            }
        }
    }
    let mut markers = RangeSetBuilder::new();
    for (line, (diagnostics, source)) in lines {
        markers
            .add(line, line, LintGutterMarker::new(diagnostics, source))
            .expect("ordered lines");
    }
    Ok(Arc::new(markers.finish()))
}

static SLOT: LazyLock<Extension> = LazyLock::new(|| {
    gutter_with_widget_marker(
        GutterConfig {
            class: "cm-gutter-lint".into(),
            markers: Some(Arc::new(|state| {
                let Some(markers) = lint_gutter_markers(state) else {
                    return Vec::new();
                };
                let rows = markers
                    .iter(0)
                    .map(|marker| marker.value.display_marker().at(marker.from))
                    .collect();
                vec![Arc::new(
                    RangeSet::of(rows, false).expect("ordered lint marker rows"),
                )]
            })),
            ..Default::default()
        },
        Arc::new(|state, widget| {
            lint_gutter_widget_marker(state, widget)
                .ok()
                .flatten()
                .map(|marker| marker.display_marker())
        }),
    )
});

/// Install a single lint gutter slot, its diagnostic markers, and its tooltip
/// state. Each diagnostic belongs to the line that contains its start, using
/// lint's configured line breaks. This does not install body lint state or a
/// provider. The host draws markers and opens and closes tooltips.
pub fn lint_gutter(config: LintGutterConfig) -> Extension {
    Extension::group([
        DIRECT_PUBLICATIONS.extension(),
        GUTTER.extension(),
        CONFIG.of(config),
        SLOT.clone(),
        GUTTER_TOOLTIP.extension(),
    ])
}

/// Read gutter markers, or return `None` if the gutter is disabled.
pub fn lint_gutter_markers(state: &EditorState) -> Option<Arc<RangeSet<LintGutterMarker>>> {
    state
        .context()
        .field(&GUTTER)
        .expect("valid gutter field")
        .map(|markers| (*markers).clone())
}

/// Combine diagnostics from line markers strictly inside a block widget.
/// Marker order is source line order, then publication order within a line.
/// A widget with no interior creates no marker.
pub fn lint_gutter_widget_marker(
    state: &EditorState,
    widget: &GutterWidget<'_>,
) -> Result<Option<LintGutterMarker>, EditError> {
    let Range { start, end } = widget.source();
    if !state.text().is_valid_range(start..end) {
        return Err(EditError::InvalidRange);
    }
    let Some(markers) = lint_gutter_markers(state) else {
        return Ok(None);
    };
    let mut diagnostics = Vec::new();
    let mut source = Vec::new();
    markers.between(start, end, |marker| {
        if start < marker.from && marker.from < end {
            diagnostics.extend_from_slice(marker.value.diagnostics());
            if let Some(rows) = &marker.value.source {
                source.extend_from_slice(rows);
            }
        }
        true
    });
    Ok((!diagnostics.is_empty()).then(|| LintGutterMarker::new(diagnostics, source)))
}

/// A native gutter tooltip plan for one line or block marker. The host owns
/// pointer dwell, cancellation, rendering, and placement. The diagnostics
/// are display values. Use [`LintGutterTooltipContent::plan`] to bind actions
/// for retained identities.
#[derive(Clone, Debug)]
pub struct LintGutterTooltip {
    pub delay: Duration,
    pub diagnostics: Vec<Diagnostic>,
}

/// Filtered rows captured for one rendered gutter marker. The host keeps this
/// as long as it keeps the marker and captures new rows when it replaces the
/// marker. The capture has no anchor position: use the current hit position
/// after the marker moves.
#[derive(Clone, Debug)]
pub struct LintGutterTooltipContent {
    diagnostics: Vec<Diagnostic>,
    identities: Vec<Arc<Diagnostic>>,
}

impl LintGutterTooltipContent {
    /// Prepare a tooltip on pointer entry. Read the current dwell delay without
    /// filtering the captured rows again. Each plan has fresh button state.
    /// Return `None` if the gutter is disabled.
    pub fn plan(&self, state: &EditorState) -> Result<Option<LintGutterTooltipPlan>, EditError> {
        self.clone().into_plan(state)
    }

    fn into_plan(self, state: &EditorState) -> Result<Option<LintGutterTooltipPlan>, EditError> {
        let context = state.context();
        if context.field(&GUTTER)?.is_none() {
            return Ok(None);
        }
        let config = context.facet(&CONFIG)?;
        let config = config.as_ref().as_ref().map_err(|err| *err)?;
        Ok(Some(LintGutterTooltipPlan {
            tooltip: LintGutterTooltip {
                delay: config.hover_time.unwrap_or(Duration::from_millis(300)),
                diagnostics: self.diagnostics,
            },
            actions: TooltipActions::new(self.identities),
        }))
    }
}

/// A gutter tooltip's display list and its retained button identities.
/// Keep one plan per rendered tooltip. The host owns its lifetime and events.
#[derive(Debug)]
pub struct LintGutterTooltipPlan {
    tooltip: LintGutterTooltip,
    actions: TooltipActions,
}

impl LintGutterTooltipPlan {
    /// Display metadata. To open the tooltip, pass a clone to
    /// [`open_lint_gutter_tooltip`] and keep this plan for button events.
    pub fn tooltip(&self) -> &LintGutterTooltip {
        &self.tooltip
    }

    /// Handle a `mousedown` or `click` on a button. Prevent the default in the
    /// host before calling, even if the action does not run. Use a monotonic time.
    /// Like [`super::LintTooltipPlan::plan_action`], this ignores events less
    /// than 100 ms after the last handled event on that button, including a
    /// stale event. The callback receives the first start and last end of the
    /// original diagnostic in current body marker layer order. A missing
    /// identity, filtered row, or invalid index produces no transaction.
    /// The host applies the returned transaction.
    pub fn plan_action(
        &mut self,
        state: &EditorState,
        diagnostic_index: usize,
        action_index: usize,
        now: Instant,
    ) -> Result<Option<Transaction>, EditError> {
        self.actions
            .plan(state, diagnostic_index, action_index, now)
    }
}

/// A displayed gutter tooltip. The anchor uses current UTF-8 byte offsets.
/// The plan contains the filtered content captured before opening the tooltip.
#[derive(Clone, Debug)]
pub struct ActiveLintGutterTooltip {
    pub position: usize,
    pub plan: Arc<LintGutterTooltip>,
}

type GutterTooltip = Option<ActiveLintGutterTooltip>;
static SET_GUTTER_TOOLTIP: LazyLock<StateEffectType<GutterTooltip>> =
    LazyLock::new(StateEffectType::new);
static GUTTER_TOOLTIP: LazyLock<StateField<GutterTooltip>> = LazyLock::new(|| {
    StateField::<GutterTooltip>::new(
        |_| Ok(None),
        |previous, update| {
            let mut tooltip = previous.clone();
            // Unlike body hover, gutter hover consults the hide policy only on edits.
            if !update.changes().is_empty() {
                tooltip = tooltip.and_then(|mut tip| {
                    let pos = tip.position;
                    if should_hide(update, pos..pos) {
                        return None;
                    }
                    tip.position = update
                        .changes()
                        .map_pos(pos, Assoc::Before, MapMode::Simple)?;
                    Some(tip)
                });
            }
            for effect in update.transaction().effects() {
                if let Some(next) = effect.get(&SET_GUTTER_TOOLTIP) {
                    tooltip = next
                        .as_ref()
                        .filter(|tip| update.state().text().is_char_boundary(tip.position))
                        .cloned();
                }
            }
            Ok(tooltip)
        },
    )
});

/// Read the open gutter tooltip. Non-document updates, including diagnostic
/// publications, keep the open list and its anchor. A document edit checks
/// [`super::LintConfig::hide_on`] with the old anchor as a point range.
/// The default hides the tooltip if the edit touches the anchor line or the
/// transaction also publishes diagnostics. Otherwise the anchor maps before
/// insertions, and the open list stays unchanged.
pub fn active_lint_gutter_tooltip(state: &EditorState) -> Option<ActiveLintGutterTooltip> {
    state
        .context()
        .field(&GUTTER_TOOLTIP)
        .expect("valid gutter tooltip field")?
        .as_ref()
        .clone()
}

/// Open a gutter tooltip after the host's dwell timer fires. Supply a plan
/// from [`LintGutterTooltipContent::plan`] (or a single-snapshot tooltip query)
/// and the current anchor position of the hit line or block. Dispatch against
/// this snapshot.
/// Return `None` when the gutter is disabled or the plan has no diagnostics.
/// Return [`EditError::InvalidRange`] for an invalid UTF-8 anchor.
pub fn open_lint_gutter_tooltip(
    state: &EditorState,
    position: usize,
    plan: LintGutterTooltip,
) -> Result<Option<Transaction>, EditError> {
    if !state.text().is_char_boundary(position) {
        return Err(EditError::InvalidRange);
    }
    if state.context().field(&GUTTER_TOOLTIP)?.is_none() || plan.diagnostics.is_empty() {
        return Ok(None);
    }
    Ok(Some(Transaction::default().with_effects([
        SET_GUTTER_TOOLTIP.of(Some(ActiveLintGutterTooltip {
            position,
            plan: Arc::new(plan),
        })),
    ])))
}

/// Close an open gutter tooltip without changing the document or selection.
/// The host decides when the pointer has left both the marker and tooltip.
pub fn close_lint_gutter_tooltip(state: &EditorState) -> Option<Transaction> {
    active_lint_gutter_tooltip(state)?;
    Some(Transaction::default().with_effects([SET_GUTTER_TOOLTIP.of(None)]))
}

static GUTTER_TOOLTIP_LIST_FILTERS: LazyLock<
    Facet<DiagnosticListFilter, Vec<DiagnosticListFilter>>,
> = LazyLock::new(Facet::collect);

/// Filter or reorder a line or widget tooltip without changing the gutter
/// marker or its severity. Filters run in extension order after
/// [`LintGutterConfig::tooltip_filter`]. A returned `Arc` can run an action
/// only if that identity is present in the current body markers. An equal
/// value copy does not match. If a value gutter marker or tooltip filter ran,
/// all rows are display-only. For a retained marker, capture the filtered
/// rows when the host renders it, not when the hover begins.
/// This extension does not install the gutter.
pub fn gutter_tooltip_list_filter(
    filter: impl Fn(Vec<Arc<Diagnostic>>, &StateContext<'_>) -> Vec<Arc<Diagnostic>>
    + Send
    + Sync
    + 'static,
) -> Extension {
    GUTTER_TOOLTIP_LIST_FILTERS.of(Arc::new(filter))
}

/// Query a line's tooltip using one snapshot for both filters and dwell delay.
/// For a retained marker, use [`capture_lint_gutter_tooltip_at`] instead.
/// Return `None` if there is no marker or the filtered list is empty.
pub fn lint_gutter_tooltip_at(
    state: &EditorState,
    line_start: usize,
) -> Result<Option<LintGutterTooltip>, EditError> {
    Ok(plan_lint_gutter_tooltip_at(state, line_start)?.map(|plan| plan.tooltip))
}

/// Query a line or widget tooltip using one snapshot for both filters and
/// dwell delay. For a retained marker, use [`capture_lint_gutter_tooltip`].
pub fn lint_gutter_tooltip(
    state: &EditorState,
    marker: &LintGutterMarker,
) -> Result<Option<LintGutterTooltip>, EditError> {
    Ok(plan_lint_gutter_tooltip(state, marker)?.map(|plan| plan.tooltip))
}

/// Bind tooltip actions for the single-snapshot [`lint_gutter_tooltip_at`]
/// query. To retain rows until pointer entry, use [`capture_lint_gutter_tooltip_at`].
pub fn plan_lint_gutter_tooltip_at(
    state: &EditorState,
    line_start: usize,
) -> Result<Option<LintGutterTooltipPlan>, EditError> {
    match capture_lint_gutter_tooltip_at(state, line_start)? {
        Some(content) => content.into_plan(state),
        None => Ok(None),
    }
}

/// Bind tooltip actions for the single-snapshot [`lint_gutter_tooltip`] query.
/// To retain rows until pointer entry, use [`capture_lint_gutter_tooltip`].
pub fn plan_lint_gutter_tooltip(
    state: &EditorState,
    marker: &LintGutterMarker,
) -> Result<Option<LintGutterTooltipPlan>, EditError> {
    match capture_lint_gutter_tooltip(state, marker)? {
        Some(content) => content.into_plan(state),
        None => Ok(None),
    }
}

/// Capture a line marker's rows when the host creates the rendered marker.
/// Return `None` for a missing marker or an empty filtered list. An empty
/// result stays empty until the host creates a new marker. An invalid UTF-8
/// byte position returns [`EditError::InvalidRange`].
pub fn capture_lint_gutter_tooltip_at(
    state: &EditorState,
    line_start: usize,
) -> Result<Option<LintGutterTooltipContent>, EditError> {
    if !state.text().is_char_boundary(line_start) {
        return Err(EditError::InvalidRange);
    }
    let Some(markers) = lint_gutter_markers(state) else {
        return Ok(None);
    };
    let Some(mark) = markers
        .iter(line_start)
        .next()
        .filter(|mark| mark.from == line_start)
    else {
        return Ok(None);
    };
    capture_lint_gutter_tooltip(state, &mark.value)
}

/// Capture the filtered rows for a line or widget marker at render time. This
/// does not change the marker or its severity. An empty list disables its
/// tooltip. Actions remain bound to diagnostic identities, not equal values.
pub fn capture_lint_gutter_tooltip(
    state: &EditorState,
    marker: &LintGutterMarker,
) -> Result<Option<LintGutterTooltipContent>, EditError> {
    let context = state.context();
    if context.field(&GUTTER)?.is_none() {
        return Ok(None);
    }
    let config = context.facet(&CONFIG)?;
    let config = config.as_ref().as_ref().map_err(|err| *err)?;
    let rows = match marker.source.as_deref() {
        Some(source) => TooltipRows::Shared(source),
        None => TooltipRows::Values(marker.diagnostics().to_vec()),
    };
    let filters = context.facet(&GUTTER_TOOLTIP_LIST_FILTERS)?;
    let (diagnostics, identities) = rows.resolve(&context, config.tooltip_filter.iter(), &filters);
    Ok(
        (!diagnostics.is_empty()).then_some(LintGutterTooltipContent {
            diagnostics,
            identities,
        }),
    )
}
