use std::{
    ops::Range,
    sync::{Arc, LazyLock},
    time::Instant,
};

use crate::{
    Assoc, EditError, EditorState, Extension, Facet, LINE_SEPARATOR, RangeTouch, StateContext,
    StateUpdate, Transaction,
    view::tooltips::{
        HoverOptions, HoverSession, HoverSide, HoverTarget, HoverTooltip, Tooltip, TooltipId,
        hover_tooltip,
    },
};

use super::{
    Diagnostic, DiagnosticFilter, DiagnosticListFilter, LintState, action_events::ActionEvents,
    lint_line_at, lint_lines, providers, published_diagnostics,
};

/// Return whether to hide a lint tooltip for an accepted update. The range
/// uses old-document bytes. Return `None` to defer to the default policy.
pub type LintTooltipHide =
    Arc<dyn Fn(&StateUpdate<'_>, Range<usize>) -> Option<bool> + Send + Sync>;

static LINT_HOVER: LazyLock<HoverTooltip> = LazyLock::new(|| {
    hover_tooltip(HoverOptions {
        hide_on: Some(Arc::new(|update, tooltip| {
            should_hide(update, tooltip.pos..tooltip.end.unwrap_or(tooltip.pos))
        })),
        ..Default::default()
    })
});

/// The native lint hover source installed with lint state. Use
/// [`lint_tooltip_at`] to resolve its content. The host supplies pointer
/// timing, layout, and rendering.
pub fn lint_hover_tooltip() -> &'static HoverTooltip {
    &LINT_HOVER
}

/// Plan the locked hover that follows successful next or previous diagnostic navigation.
/// Apply the selection transaction first. Pass its proposed diagnostic range and
/// the resulting state. The hover closes on a document change or when the main
/// selection head leaves that range. The host still renders the hover.
pub fn plan_lint_navigation_hover(
    state: &EditorState,
    session: &mut HoverSession,
    destination: Range<usize>,
) -> Result<Option<Transaction>, EditError> {
    Ok(bind_lint_navigation_hover(state, session, destination)?.map(|(plan, _, _)| plan))
}

/// Plan a keyboard hover and capture its filtered rows in the same lookup.
/// Retain the button binding only while the accepted tooltip ID is active.
pub fn bind_lint_navigation_hover(
    state: &EditorState,
    session: &mut HoverSession,
    destination: Range<usize>,
) -> Result<Option<(Transaction, TooltipId, LintTooltipPlan)>, EditError> {
    if LINT_HOVER.active(state).is_none()
        || !state.text().is_char_boundary(destination.start)
        || !state.text().is_char_boundary(destination.end)
    {
        return Ok(None);
    }
    let Some(result) = plan_lint_tooltip_at(state, destination.start, Assoc::After)? else {
        return Ok(None);
    };
    let target = HoverTarget {
        pos: destination.start,
        side: HoverSide::After,
    };
    let Some(request) = session
        .activate_hover(
            state,
            target,
            Some(&LINT_HOVER),
            Some(Arc::new(move |update| {
                !update.changes().is_empty()
                    || !(destination.start..=destination.end)
                        .contains(&update.state().selection().main().head())
            })),
        )
        .pop()
    else {
        return Ok(None);
    };
    let mut tooltip = Tooltip::new(result.tooltip.range.start);
    tooltip.above = true;
    tooltip.end = Some(result.tooltip.range.end);
    let id = tooltip.id();
    Ok(session
        .complete(state, request, vec![tooltip])
        .map(|effect| (Transaction::default().with_effects([effect]), id, result)))
}

pub(super) fn should_hide(update: &StateUpdate<'_>, range: Range<usize>) -> bool {
    let configs = update
        .state()
        .facet(&providers::LINTERS)
        .expect("valid lint configuration");
    let mut decision = None;
    for callback in providers::combine_callbacks(
        configs
            .iter()
            .filter_map(|input| input.config.hide_on.as_ref()),
    ) {
        decision = callback(update, range.clone());
        if decision == Some(true) {
            break;
        }
    }
    if let Some(hide) = decision {
        return hide;
    }
    if update
        .transaction()
        .effects()
        .iter()
        .any(|effect| published_diagnostics(effect, update).is_some())
    {
        return true;
    }
    let start = update.start();
    let separator = start
        .facet(&LINE_SEPARATOR)
        .expect("valid line separator facet");
    let lines = lint_lines(start).expect("valid lint line projection");
    lint_line_at(&lines, separator.as_deref(), range.start).is_none_or(|line| {
        update
            .changes()
            .touches_range(line.start..line.end.max(range.end))
            != RangeTouch::None
    })
}

/// The source segment and display list for a lint tooltip. The segment is in
/// current UTF-8 byte coordinates. It does not change when filters modify the
/// display list. The display values do not identify active diagnostics. Use
/// [`plan_lint_tooltip_at`] to bind actions for retained diagnostic identities.
#[derive(Clone, Debug)]
pub struct LintTooltip {
    pub range: Range<usize>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Find the first matching diagnostic segment in marker layer order. At a
/// segment edge, use the requested side; a point can match on either side.
/// A filter may produce an empty list without changing the selected segment.
pub fn lint_tooltip_at(
    state: &EditorState,
    position: usize,
    side: Assoc,
) -> Result<Option<LintTooltip>, EditError> {
    Ok(plan_lint_tooltip_at(state, position, side)?.map(|plan| plan.tooltip))
}

/// Bind a rendered body tooltip to its diagnostic identities. Create a new
/// plan for each new hover and keep it for the lifetime of those buttons.
/// A [`tooltip_list_filter`] can reorder or remove rows without losing their
/// identities. New rows and all rows from value filters are display-only.
#[derive(Debug)]
pub struct LintTooltipPlan {
    tooltip: LintTooltip,
    actions: TooltipActions,
}

impl LintTooltipPlan {
    /// The tooltip's display metadata captured when the plan was built.
    pub fn tooltip(&self) -> &LintTooltip {
        &self.tooltip
    }

    /// Handle a `mousedown` or `click` on a rendered action button.
    /// Prevent the event's default in the host before calling this method,
    /// even when the action does not run. Use a monotonic event time.
    ///
    /// The first event is handled immediately. Ignore events on the same
    /// button less than 100 ms after the last handled event. An event on a
    /// stale bound button also starts this interval. Ignored events do not
    /// extend it.
    ///
    /// Look up the original diagnostic in the current state's body markers.
    /// The callback gets the first start and last end in marker layer order,
    /// not the old tooltip segment or the full range used by [`super::run_action`].
    /// Return `None` if the button is stale, filtered, suppressed, or invalid.
    /// The host applies the returned transaction and manages tooltip lifetime.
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

#[derive(Debug, Default)]
pub(super) struct TooltipActions {
    identities: Vec<Arc<Diagnostic>>,
    events: ActionEvents,
}

impl TooltipActions {
    pub(super) fn new(identities: Vec<Arc<Diagnostic>>) -> Self {
        Self {
            identities,
            ..Self::default()
        }
    }

    pub(super) fn plan(
        &mut self,
        state: &EditorState,
        diagnostic_index: usize,
        action_index: usize,
        now: Instant,
    ) -> Result<Option<Transaction>, EditError> {
        let Some(diagnostic) = self.identities.get(diagnostic_index) else {
            return Ok(None);
        };
        let Some(action) = diagnostic.actions.get(action_index) else {
            return Ok(None);
        };
        self.events
            .handle((diagnostic_index, action_index), now, || {
                action.plan_at_marker_range(state, diagnostic)
            })
    }
}

/// Resolve the same body segment and display list as [`lint_tooltip_at`] and
/// bind actions for retained rows to their original body diagnostics.
pub fn plan_lint_tooltip_at(
    state: &EditorState,
    position: usize,
    side: Assoc,
) -> Result<Option<LintTooltipPlan>, EditError> {
    if !state.text().is_char_boundary(position) {
        return Err(EditError::InvalidRange);
    }
    let Some(lint) = LintState::get(state) else {
        return Ok(None);
    };
    let mut found = None;
    lint.markers().between(position, position, |mark| {
        if mark.from == mark.to
            || ((position > mark.from || side == Assoc::After)
                && (position < mark.to || side == Assoc::Before))
        {
            found = Some((mark.from..mark.to, mark.value.clone()));
            false
        } else {
            true
        }
    });
    Ok(found.map(|(range, source)| {
        let (diagnostics, identities) =
            filter_body_rows(state, TooltipRows::Shared(source.diagnostics()));
        LintTooltipPlan {
            tooltip: LintTooltip { range, diagnostics },
            actions: TooltipActions::new(identities),
        }
    }))
}

static TOOLTIP_LIST_FILTERS: LazyLock<Facet<DiagnosticListFilter, Vec<DiagnosticListFilter>>> =
    LazyLock::new(Facet::collect);

/// Filter or reorder the body tooltip's display list without changing its
/// segment, markers, or panel rows. Filters run in extension order after the
/// [`super::LintConfig::tooltip_filter`] callbacks. A returned `Arc` can run
/// an action only if that identity is present in the current body markers.
/// An equal value copy does not match. If a value tooltip filter ran, all
/// rows are display-only.
/// This extension does not install lint state.
pub fn tooltip_list_filter(
    filter: impl Fn(Vec<Arc<Diagnostic>>, &StateContext<'_>) -> Vec<Arc<Diagnostic>>
    + Send
    + Sync
    + 'static,
) -> Extension {
    TOOLTIP_LIST_FILTERS.of(Arc::new(filter))
}

/// Apply body tooltip filters to the diagnostics already selected by the host.
/// Value filters run first. List filters receive freshly wrapped values, not
/// marker identities. The result is display metadata only.
pub fn filter_tooltip_diagnostics(
    state: &EditorState,
    diagnostics: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    filter_body_rows(state, TooltipRows::Values(diagnostics)).0
}

fn filter_body_rows(
    state: &EditorState,
    rows: TooltipRows<'_>,
) -> (Vec<Diagnostic>, Vec<Arc<Diagnostic>>) {
    let context = state.context();
    let configs = context
        .facet(&providers::LINTERS)
        .expect("valid lint configuration");
    let filters = context
        .facet(&TOOLTIP_LIST_FILTERS)
        .expect("valid tooltip list filters");
    rows.resolve(
        &context,
        providers::combine_callbacks(
            configs
                .iter()
                .filter_map(|input| input.config.tooltip_filter.as_ref()),
        ),
        &filters,
    )
}

pub(super) enum TooltipRows<'a> {
    Values(Vec<Diagnostic>),
    Shared(&'a [Arc<Diagnostic>]),
}

impl TooltipRows<'_> {
    pub(super) fn resolve<'a>(
        self,
        state: &StateContext<'_>,
        mut value_filters: impl Iterator<Item = &'a DiagnosticFilter>,
        list_filters: &[DiagnosticListFilter],
    ) -> (Vec<Diagnostic>, Vec<Arc<Diagnostic>>) {
        let rows = if let Some(first) = value_filters.next() {
            let values = match self {
                Self::Values(values) => values,
                Self::Shared(rows) => rows.iter().map(|d| d.as_ref().clone()).collect(),
            };
            let values =
                value_filters.fold(first(values, state), |values, filter| filter(values, state));
            Self::Values(values)
        } else {
            self
        };
        let (preserve_identity, mut rows) = match rows {
            Self::Shared(rows) => (true, rows.to_vec()),
            Self::Values(values) if list_filters.is_empty() => {
                return (values, Vec::new());
            }
            Self::Values(values) => (false, values.into_iter().map(Arc::new).collect()),
        };
        for filter in list_filters {
            rows = filter(rows, state);
        }
        let identities = if preserve_identity {
            rows.clone()
        } else {
            Vec::new()
        };
        (
            rows.into_iter().map(Arc::unwrap_or_clone).collect(),
            identities,
        )
    }
}
