use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

use crate::{
    Assoc, EditError, EditorState, LINE_SEPARATOR, RangeTouch, StateUpdate, Transaction,
    view::tooltips::{
        HoverOptions, HoverSession, HoverSide, HoverTarget, HoverTooltip, Tooltip, hover_tooltip,
    },
};

use super::{
    Diagnostic, DiagnosticMarker, LintState, lint_line_at, lint_lines, markers, providers,
    published_diagnostics,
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
    if LINT_HOVER.active(state).is_none()
        || !state.text().is_char_boundary(destination.start)
        || !state.text().is_char_boundary(destination.end)
    {
        return Ok(None);
    }
    let Some(result) = lint_tooltip_at(state, destination.start, Assoc::After)? else {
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
    let mut tooltip = Tooltip::new(result.range.start);
    tooltip.above = true;
    tooltip.end = Some(result.range.end);
    Ok(session
        .complete(state, request, vec![tooltip])
        .map(|effect| Transaction::default().with_effects([effect])))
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
        .any(|effect| published_diagnostics(effect, update, None).is_some())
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
/// [`plan_lint_tooltip_at`] to bind actions for an unfiltered body tooltip.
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
    Ok(resolve_tooltip(state, position, side)?.map(|(tooltip, _)| tooltip))
}

/// Bind a rendered body tooltip to its diagnostic identities. Create a new
/// plan for each new hover and keep it for the lifetime of those buttons.
/// A value-list tooltip filter can return copies or new diagnostics. If any
/// such filter runs, the plan contains display metadata only.
#[derive(Debug)]
pub struct LintTooltipPlan {
    tooltip: LintTooltip,
    source: Option<DiagnosticMarker>,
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
        self.actions.plan(
            state,
            self.source.as_ref().map(DiagnosticMarker::diagnostics),
            diagnostic_index,
            action_index,
            now,
        )
    }
}

#[derive(Debug, Default)]
pub(super) struct TooltipActions {
    fired: HashMap<(usize, usize), Instant>,
}

impl TooltipActions {
    pub(super) fn plan(
        &mut self,
        state: &EditorState,
        source: Option<&[Arc<Diagnostic>]>,
        diagnostic_index: usize,
        action_index: usize,
        now: Instant,
    ) -> Result<Option<Transaction>, EditError> {
        let Some(diagnostic) = source.and_then(|rows| rows.get(diagnostic_index)) else {
            return Ok(None);
        };
        let Some(action) = diagnostic.actions.get(action_index) else {
            return Ok(None);
        };
        let button = (diagnostic_index, action_index);
        if self
            .fired
            .get(&button)
            .is_some_and(|last| now.saturating_duration_since(*last) < Duration::from_millis(100))
        {
            return Ok(None);
        }
        let transaction = LintState::get(state)
            .and_then(|lint| markers::find_selection(lint.markers(), Some(diagnostic), 0))
            .map(|found| (action.apply)(state, found.range))
            .transpose()?;
        self.fired.insert(button, now);
        Ok(transaction)
    }
}

/// Resolve the same body segment and display list as [`lint_tooltip_at`] and
/// bind the unfiltered actions to the original body diagnostics.
pub fn plan_lint_tooltip_at(
    state: &EditorState,
    position: usize,
    side: Assoc,
) -> Result<Option<LintTooltipPlan>, EditError> {
    Ok(
        resolve_tooltip(state, position, side)?.map(|(tooltip, source)| LintTooltipPlan {
            tooltip,
            source,
            actions: TooltipActions::default(),
        }),
    )
}

fn resolve_tooltip(
    state: &EditorState,
    position: usize,
    side: Assoc,
) -> Result<Option<(LintTooltip, Option<DiagnosticMarker>)>, EditError> {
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
        let values = source.diagnostics().iter().map(|d| (**d).clone()).collect();
        let (diagnostics, filtered) = filter_display_diagnostics(state, values);
        (
            LintTooltip { range, diagnostics },
            (!filtered).then_some(source),
        )
    }))
}

/// Apply the installed tooltip filters in extension order to the diagnostics
/// already selected by the host. This does not change markers or panel rows.
/// The result is display metadata and does not supply action identities.
pub fn filter_tooltip_diagnostics(
    state: &EditorState,
    diagnostics: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    filter_display_diagnostics(state, diagnostics).0
}

fn filter_display_diagnostics(
    state: &EditorState,
    mut diagnostics: Vec<Diagnostic>,
) -> (Vec<Diagnostic>, bool) {
    let context = state.context();
    let configs = context
        .facet(&providers::LINTERS)
        .expect("valid lint configuration");
    let mut filtered = false;
    for filter in providers::combine_callbacks(
        configs
            .iter()
            .filter_map(|input| input.config.tooltip_filter.as_ref()),
    ) {
        filtered = true;
        diagnostics = filter(diagnostics, &context);
    }
    (diagnostics, filtered)
}
