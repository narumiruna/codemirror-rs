//! Lossless gutter markers and tooltip plans.
//!
//! Capture rows when rendering a marker. Prepare a plan on pointer entry, then
//! open it at the current hit position after dwell. The host owns hit testing,
//! dwell and cancellation, placement below the marker, and pointer dismissal.

use std::{
    collections::BTreeMap,
    ops::Range,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

use codemirror_state::{
    Assoc, ConfigurationError, EditError, MapMode, RangeValue,
    utf16::{
        EditorState, Extension, Facet, RangeSet, RangeSetBuilder, StateContext, StateEffectType,
        StateField, StateFieldOptions, Text, TransactionPlan,
    },
};

use crate::lint::Severity;

use super::{
    Diagnostic,
    action::ButtonEvents,
    hover::{TooltipFilter, hide_tooltip},
    plan, publication,
};

/// Select or reorder the published diagnostics before grouping by line.
/// The callback reads the result state. It does not filter body markers.
pub type GutterFilter =
    Arc<dyn Fn(Vec<Arc<Diagnostic>>, &StateContext<'_>) -> Vec<Arc<Diagnostic>> + Send + Sync>;

/// A line-start marker containing the diagnostic identities in filtered order.
#[derive(Clone, Debug)]
pub struct LintGutterMarker(Arc<[Arc<Diagnostic>]>);

impl LintGutterMarker {
    pub fn diagnostics(&self) -> &[Arc<Diagnostic>] {
        &self.0
    }

    pub fn severity(&self) -> Severity {
        self.0
            .iter()
            .map(|d| d.severity)
            .max()
            .expect("nonempty gutter marker")
    }
}

impl RangeValue for LintGutterMarker {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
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

/// Settings for one gutter slot. Install them with [`lint_gutter_with_config`].
#[derive(Clone, Default)]
pub struct LintGutterConfig {
    pub marker_filter: Option<GutterFilter>,
    /// Filter at marker render time. An empty result disables its tooltip.
    pub tooltip_filter: Option<TooltipFilter>,
    /// Read at pointer entry. Defaults to 300 ms.
    pub hover_time: Option<Duration>,
}

type Options = Result<LintGutterConfig, ConfigurationError>;
static CONFIG: LazyLock<Facet<LintGutterConfig, Options>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&LintGutterConfig]| {
        fn merge<T>(
            mut values: impl Iterator<Item = T>,
            equal: impl Fn(&T, &T) -> bool,
        ) -> Result<Option<T>, ConfigurationError> {
            let first = values.next();
            if first
                .as_ref()
                .is_some_and(|first| values.any(|v| !equal(first, &v)))
            {
                return Err(ConfigurationError::InvalidFieldData);
            }
            Ok(first)
        }
        Ok(LintGutterConfig {
            marker_filter: merge(
                inputs.iter().filter_map(|c| c.marker_filter.clone()),
                Arc::ptr_eq,
            )?,
            tooltip_filter: merge(
                inputs.iter().filter_map(|c| c.tooltip_filter.clone()),
                Arc::ptr_eq,
            )?,
            hover_time: merge(inputs.iter().filter_map(|c| c.hover_time), PartialEq::eq)?,
        })
    })
});

static GUTTER: LazyLock<StateField<RangeSet<LintGutterMarker>>> = LazyLock::new(|| {
    StateField::define_shared(
        |state| {
            state
                .facet(&CONFIG)?
                .as_ref()
                .as_ref()
                .map_err(|err| *err)?;
            Ok(Arc::new(RangeSet::empty()))
        },
        |old, update| {
            let config = update.state().facet(&CONFIG)?;
            let filter = &config.as_ref().as_ref().map_err(|err| *err)?.marker_filter;
            let mut result = None;
            for effect in &update.transaction().effects {
                if let Some(diagnostics) = publication(effect, update)? {
                    let text = update.state().text();
                    let markers = match filter {
                        Some(filter) => group(text, filter(diagnostics.to_vec(), update.state())),
                        None => group(text, diagnostics.iter().cloned()),
                    }?;
                    result = Some(Arc::new(markers));
                }
            }
            if let Some(result) = result {
                Ok(result)
            } else if update.changes().is_empty() || old.is_empty() {
                Ok(old.clone())
            } else {
                old.map_desc(update.changes())
                    .map(Arc::new)
                    .map_err(|_| ConfigurationError::InvalidFieldData)
            }
        },
        StateFieldOptions::default(),
    )
});

/// Install a gutter with the given marker filter and default tooltip settings.
pub fn lint_gutter(filter: Option<GutterFilter>) -> Extension {
    lint_gutter_with_config(LintGutterConfig {
        marker_filter: filter,
        ..Default::default()
    })
}

/// Install gutter markers and tooltip state, not body lint or a provider.
/// Explicit values for the same setting must agree. Reuse each filter's
/// `Arc` across registrations. Reconfiguration alone does not rebuild markers
/// or recapture a rendered marker's rows.
pub fn lint_gutter_with_config(config: LintGutterConfig) -> Extension {
    Extension::group([
        CONFIG.of(config),
        (&*GUTTER).into(),
        (&*GUTTER_TOOLTIP).into(),
    ])
}

/// Read the markers for the gutter slot. Return `None` if it is not installed.
pub fn lint_gutter_markers(
    state: &EditorState,
) -> Result<Option<Arc<RangeSet<LintGutterMarker>>>, EditError> {
    state.field(&GUTTER).map_err(Into::into)
}

/// Aggregate the markers strictly inside a widget block. Exclude markers on
/// both endpoints and preserve the order stored in the gutter marker set.
pub fn lint_gutter_widget_marker(
    state: &EditorState,
    block: Range<usize>,
) -> Result<Option<LintGutterMarker>, EditError> {
    if block.start > block.end || block.end > state.text().len() {
        return Err(EditError::InvalidRange);
    }
    let Some(markers) = lint_gutter_markers(state)? else {
        return Ok(None);
    };
    let mut rows = Vec::new();
    markers.between(block.start, block.end, |marker| {
        if block.start < marker.from && marker.from < block.end {
            rows.extend_from_slice(marker.value.diagnostics());
        }
        true
    });
    Ok((!rows.is_empty()).then(|| LintGutterMarker(rows.into())))
}

/// Filtered rows for one rendered line or widget marker. Keep this capture
/// until the host replaces the marker. It does not store a document position.
#[derive(Clone, Debug)]
pub struct LintGutterTooltipContent(Arc<[Arc<Diagnostic>]>);

impl LintGutterTooltipContent {
    /// On pointer entry, read the current dwell delay without filtering again.
    /// Return `None` if the gutter is disabled. Use a fresh plan for each hover.
    pub fn plan(&self, state: &EditorState) -> Result<Option<LintGutterTooltipPlan>, EditError> {
        if state.field(&GUTTER)?.is_none() {
            return Ok(None);
        }
        let config = state.facet(&CONFIG)?;
        let config = config.as_ref().as_ref().map_err(|err| *err)?;
        Ok(Some(LintGutterTooltipPlan {
            tooltip: Arc::new(LintGutterTooltip {
                delay: config.hover_time.unwrap_or(Duration::from_millis(300)),
                diagnostics: self.0.clone(),
            }),
            actions: ButtonEvents::default(),
        }))
    }
}

/// Capture a line or widget marker's rows when the host renders it. This
/// does not change the marker or its severity. An empty result stays empty
/// until the host replaces the rendered marker.
pub fn capture_lint_gutter_tooltip(
    state: &EditorState,
    marker: &LintGutterMarker,
) -> Result<Option<LintGutterTooltipContent>, EditError> {
    if state.field(&GUTTER)?.is_none() {
        return Ok(None);
    }
    let config = state.facet(&CONFIG)?;
    let config = config.as_ref().as_ref().map_err(|err| *err)?;
    let rows = match &config.tooltip_filter {
        Some(filter) => filter(marker.diagnostics().to_vec(), state).into(),
        None => marker.0.clone(),
    };
    Ok((!rows.is_empty()).then_some(LintGutterTooltipContent(rows)))
}

/// Capture at an exact current marker position, not at an interior offset
/// on the same line. Units through EOF are valid, even inside surrogate pairs.
pub fn capture_lint_gutter_tooltip_at(
    state: &EditorState,
    marker_position: usize,
) -> Result<Option<LintGutterTooltipContent>, EditError> {
    if marker_position > state.text().len() {
        return Err(EditError::InvalidRange);
    }
    let Some(markers) = lint_gutter_markers(state)? else {
        return Ok(None);
    };
    let Some(marker) = markers
        .iter(marker_position)
        .next()
        .filter(|m| m.from == marker_position)
    else {
        return Ok(None);
    };
    capture_lint_gutter_tooltip(state, &marker.value)
}

/// Query and bind a tooltip in one snapshot. For a retained marker, capture
/// its rows at render time with [`capture_lint_gutter_tooltip_at`] instead.
pub fn plan_lint_gutter_tooltip_at(
    state: &EditorState,
    marker_position: usize,
) -> Result<Option<LintGutterTooltipPlan>, EditError> {
    match capture_lint_gutter_tooltip_at(state, marker_position)? {
        Some(content) => content.plan(state),
        None => Ok(None),
    }
}

/// The dwell delay and display rows for this hover. Exact units and source
/// identities are retained. Display rows do not imply live actions.
#[derive(Debug)]
pub struct LintGutterTooltip {
    pub delay: Duration,
    pub diagnostics: Arc<[Arc<Diagnostic>]>,
}

/// One hover presentation and its bound button event state.
#[derive(Debug)]
pub struct LintGutterTooltipPlan {
    tooltip: Arc<LintGutterTooltip>,
    actions: ButtonEvents,
}

impl LintGutterTooltipPlan {
    pub fn tooltip(&self) -> &LintGutterTooltip {
        &self.tooltip
    }

    /// Execute a button in its owning editor. Retain this binding for paired events.
    pub fn run_action(
        &mut self,
        host: &mut dyn super::ActionHost,
        row: usize,
        button: usize,
        now: Instant,
    ) -> Result<bool, EditError> {
        self.actions
            .run(host, &self.tooltip.diagnostics, row, button, now)
    }

    /// For a state-only action, the host prevents the default event and applies
    /// any returned plan, including its selection and scroll request. Use
    /// monotonic times. Events on the same button less than 100 ms apart are
    /// ignored. A row acts only if its exact identity has current body markers.
    /// The callback receives live endpoints in marker layer order.
    pub fn plan_action(
        &mut self,
        state: &EditorState,
        row: usize,
        button: usize,
        now: Instant,
    ) -> Result<Option<TransactionPlan>, EditError> {
        self.actions
            .plan(state, &self.tooltip.diagnostics, row, button, now)
    }
}

/// The open hover at its current document anchor, in UTF-16 units. Compare
/// presentation `Arc`s to retain rendered rows and button state when it maps.
#[derive(Clone, Debug)]
pub struct ActiveLintGutterTooltip {
    pub position: usize,
    pub tooltip: Arc<LintGutterTooltip>,
}

type ActiveTooltip = Option<ActiveLintGutterTooltip>;
static SET_GUTTER_TOOLTIP: LazyLock<StateEffectType<ActiveTooltip>> =
    LazyLock::new(StateEffectType::new);
static GUTTER_TOOLTIP: LazyLock<StateField<ActiveTooltip>> = LazyLock::new(|| {
    StateField::new(
        |_| Ok(None),
        |old: &ActiveTooltip, update| {
            let mut next = match old {
                Some(tip) if !update.changes().is_empty() => {
                    let pos = tip.position;
                    if hide_tooltip(update, pos..pos)? {
                        None
                    } else {
                        update
                            .changes()
                            .map_pos(pos, Assoc::Before, MapMode::Simple)
                            .map(|position| ActiveLintGutterTooltip {
                                position,
                                tooltip: tip.tooltip.clone(),
                            })
                    }
                }
                _ => old.clone(),
            };
            for effect in &update.transaction().effects {
                if let Some(active) = effect.get(&SET_GUTTER_TOOLTIP) {
                    next = active
                        .as_ref()
                        .filter(|tip| tip.position <= update.state().text().len())
                        .cloned();
                }
            }
            Ok(next)
        },
    )
});

/// Read the open gutter tooltip. Selection and publication alone retain it.
/// On an edit, apply [`super::hover::tooltip_hide_on`] if configured. By
/// default an edit hides it if it touches the old anchor's stored line or
/// also publishes diagnostics. Otherwise map the anchor before insertions.
pub fn active_lint_gutter_tooltip(
    state: &EditorState,
) -> Result<Option<ActiveLintGutterTooltip>, EditError> {
    Ok(state
        .field(&GUTTER_TOOLTIP)?
        .and_then(|active| active.as_ref().clone()))
}

/// After dwell, pass the current anchor from the host hit test and apply
/// against this snapshot. Cancel in the host if the target is unavailable.
/// Keep `hover` to handle the rendered buttons. An invalid anchor errors;
/// a disabled gutter returns `None`.
pub fn open_lint_gutter_tooltip(
    state: &EditorState,
    position: usize,
    hover: &LintGutterTooltipPlan,
) -> Result<Option<TransactionPlan>, EditError> {
    if position > state.text().len() {
        return Err(EditError::InvalidRange);
    }
    if state.field(&GUTTER_TOOLTIP)?.is_none() {
        return Ok(None);
    }
    let mut plan = plan(state)?;
    plan.effects
        .push(SET_GUTTER_TOOLTIP.of(Some(ActiveLintGutterTooltip {
            position,
            tooltip: hover.tooltip.clone(),
        })));
    Ok(Some(plan))
}

/// Request dismissal, for example after the pointer leaves both the marker
/// and the tooltip. Do not change the document or selection.
pub fn close_lint_gutter_tooltip(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    if active_lint_gutter_tooltip(state)?.is_none() {
        return Ok(None);
    }
    let mut plan = plan(state)?;
    plan.effects.push(SET_GUTTER_TOOLTIP.of(None));
    Ok(Some(plan))
}

fn group(
    text: &Text,
    diagnostics: impl IntoIterator<Item = Arc<Diagnostic>>,
) -> Result<RangeSet<LintGutterMarker>, ConfigurationError> {
    let mut lines: BTreeMap<usize, Vec<Arc<Diagnostic>>> = BTreeMap::new();
    for diagnostic in diagnostics {
        let line = text
            .line_at(
                usize::try_from(diagnostic.range.start)
                    .map_err(|_| ConfigurationError::InvalidFieldData)?,
            )
            .ok_or(ConfigurationError::InvalidFieldData)?;
        lines.entry(line.range.start).or_default().push(diagnostic);
    }
    let mut markers = RangeSetBuilder::new();
    for (line, diagnostics) in lines {
        markers
            .add(line, line, LintGutterMarker(diagnostics.into()))
            .expect("ordered gutter markers");
    }
    Ok(markers.finish())
}
