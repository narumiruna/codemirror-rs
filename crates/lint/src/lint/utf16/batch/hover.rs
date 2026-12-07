//! Body hover and locked keyboard hover in UTF-16 units.

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
    time::Instant,
};

use codemirror_state::{
    Assoc, ConfigurationError, EditError, RangeTouch,
    utf16::{
        EditorState, Extension, SelectionRange, StateEffect, StateEffectType, StateField,
        StateUpdate, TransactionPlan,
    },
};
use codemirror_view::view::utf16::tooltips::{
    HoverOptions, HoverRequest, HoverSession, HoverTooltip, Tooltip, TooltipId, hover_tooltip,
};

use crate::lint::providers::combine_callbacks;

use super::{
    BATCH, Diagnostic,
    action::ButtonEvents,
    config::{CONFIG, Input},
};

/// Filter the display rows for a tooltip without changing its markers.
/// Reuse one allocation to share callback identity across registrations.
pub type TooltipFilter =
    Arc<dyn Fn(Vec<Arc<Diagnostic>>, &EditorState) -> Vec<Arc<Diagnostic>> + Send + Sync>;

static LINT_HOVER: LazyLock<HoverTooltip> = LazyLock::new(|| {
    hover_tooltip(HoverOptions {
        hide_on: Some(Arc::new(|update, tooltip| {
            hide_tooltip(update, tooltip.pos..tooltip.end.unwrap_or(tooltip.pos))
                .expect("valid lint hover configuration")
        })),
        ..HoverOptions::default()
    })
});

/// The body hover source installed with batch lint. After a pointer hit,
/// call [`plan_lint_tooltip_at`]. Use [`LintTooltipPlan::complete`] for a
/// timed session request or [`LintTooltipPlan::show`] for a direct hit.
/// Read the accepted section here or in the shared hover host.
/// Keyboard and gutter presentations have their own lifecycles.
pub fn lint_hover_tooltip() -> &'static HoverTooltip {
    &LINT_HOVER
}

/// Install a body tooltip filter. Filters run in extension precedence order.
/// A filtered empty list retains the tooltip's anchor and range.
pub fn tooltip_filter(filter: TooltipFilter) -> Extension {
    Extension::group([super::extension(), CONFIG.of(Input::TooltipFilter(filter))])
}

/// The marker segment and display rows for one body hit. Rendering and
/// hover timing are host responsibilities.
#[derive(Clone, Debug)]
pub struct LintTooltip {
    pub range: Range<usize>,
    pub diagnostics: Vec<Arc<Diagnostic>>,
}

impl LintTooltip {
    /// Bind the captured rows to one set of host-rendered action buttons.
    pub fn bind_actions(&self) -> LintTooltipPlan {
        LintTooltipPlan::new(self.clone())
    }
}

#[derive(Clone)]
struct NavigationHover {
    tooltip: Arc<LintTooltip>,
    target: SelectionRange,
}

static SET_NAVIGATION_HOVER: LazyLock<StateEffectType<NavigationHover>> =
    LazyLock::new(StateEffectType::new);

static NAVIGATION_HOVER: LazyLock<StateField<Option<NavigationHover>>> = LazyLock::new(|| {
    StateField::new(
        |_| Ok(None),
        |old: &Option<NavigationHover>, update| {
            let mut next = match old {
                Some(hover) if !should_hide(hover, update)? => Some(hover.clone()),
                _ => None,
            };
            // Activation is a separate dispatch. A new hover is not tested
            // against its lock until the next transaction.
            for effect in &update.transaction().effects {
                if let Some(hover) = effect.get(&SET_NAVIGATION_HOVER) {
                    next = Some(hover.clone());
                }
            }
            Ok(next)
        },
    )
});

pub(super) fn navigation_hover_extension() -> Extension {
    (&*NAVIGATION_HOVER).into()
}

/// A hide callback. The range is a body or keyboard hover's displayed
/// segment, or a gutter tooltip's anchor (`pos..pos`), in old UTF-16 units.
pub type TooltipHide = Arc<dyn Fn(&StateUpdate<'_>, Range<usize>) -> Option<bool> + Send + Sync>;

/// Configure lint tooltip dismissal without installing lint. Use the result
/// configuration. In extension order, stop at the first `Some(true)`;
/// otherwise use the last result. `None` defers to the default. A body hover
/// closes by default on publication or an edit that touches its old stored
/// line or segment. Otherwise View maps its anchors. A keyboard hover must
/// still satisfy its lock. A gutter tooltip checks the policy only on edits.
pub fn tooltip_hide_on(hide: TooltipHide) -> Extension {
    CONFIG.of(Input::TooltipHide(hide))
}

/// Hide callback for [`navigation_hover_hide_on`].
pub type NavigationHoverHide = TooltipHide;

/// Install batch lint and configure its tooltip hide policy. See
/// [`tooltip_hide_on`]. The keyboard hover always closes on edits or when
/// the main head leaves its destination. Otherwise the default closes it on
/// diagnostic publication.
pub fn navigation_hover_hide_on(hide: NavigationHoverHide) -> Extension {
    Extension::group([super::extension(), tooltip_hide_on(hide)])
}

fn should_hide(
    hover: &NavigationHover,
    update: &StateUpdate<'_>,
) -> Result<bool, ConfigurationError> {
    let head = update.state().selection().main().head();
    if !update.changes().is_empty()
        || !(hover.target.anchor()..=hover.target.head()).contains(&head)
    {
        return Ok(true);
    }
    hide_tooltip(update, hover.tooltip.range.clone())
}

pub(super) fn hide_tooltip(
    update: &StateUpdate<'_>,
    range: Range<usize>,
) -> Result<bool, ConfigurationError> {
    let inputs = update.state().facet(&CONFIG)?;
    let callbacks = inputs.iter().filter_map(|input| match input {
        Input::TooltipHide(hide) => Some(hide),
        _ => None,
    });
    let mut decision = None;
    for hide in combine_callbacks(callbacks) {
        decision = hide(update, range.clone());
        if decision == Some(true) {
            break;
        }
    }
    if let Some(hide) = decision {
        return Ok(hide);
    }
    for effect in &update.transaction().effects {
        if super::publication(effect, update)?.is_some() {
            return Ok(true);
        }
    }
    Ok(!update.changes().is_empty()
        && update
            .start()
            .text()
            .line_at(range.start)
            .is_none_or(|line| {
                update
                    .changes()
                    .touches_range(line.range.start..line.range.end.max(range.end))
                    != RangeTouch::None
            }))
}

/// Read the current keyboard hover. Place it above its segment. Use
/// [`Arc::ptr_eq`] after each view update to keep, replace, or
/// dismiss the presentation. Bind actions once per new presentation.
/// The host owns drawing and event delivery.
pub fn active_navigation_hover(state: &EditorState) -> Result<Option<Arc<LintTooltip>>, EditError> {
    Ok(state
        .field(&NAVIGATION_HOVER)?
        .and_then(|hover| hover.as_ref().as_ref().map(|hover| hover.tooltip.clone())))
}

/// After accepting the navigation transaction, look for a body tooltip at
/// the original destination's anchor, on its after side, in the accepted
/// state. Dispatch the returned plan separately, with normal filters. An
/// accepted activation replaces the current body hover, even if the filtered
/// list is empty. A miss leaves the current hover unchanged. The destination's
/// directed endpoints (not the segment bounds or accepted selection) lock the
/// hover.
pub fn plan_navigation_hover(
    state: &EditorState,
    target: SelectionRange,
) -> Result<Option<TransactionPlan>, EditError> {
    if target.anchor() > state.text().len() {
        return Ok(None);
    }
    let Some(tooltip) = lint_tooltip_at(state, target.anchor(), Assoc::After)? else {
        return Ok(None);
    };
    let mut plan = super::plan(state)?;
    // Stock lint uses one source for both presentations. Retire the pointer
    // section in the activation transaction, not in the selection transaction.
    if LINT_HOVER
        .active(state)
        .is_some_and(|hover| !hover.tooltips().is_empty())
    {
        plan.effects.push(LINT_HOVER.close());
    }
    plan.effects.push(SET_NAVIGATION_HOVER.of(NavigationHover {
        tooltip: Arc::new(tooltip),
        target,
    }));
    Ok(Some(plan))
}

/// The captured display rows and event times for one rendered tooltip.
#[derive(Debug)]
pub struct LintTooltipPlan {
    tooltip: LintTooltip,
    actions: ButtonEvents,
}

impl LintTooltipPlan {
    fn new(tooltip: LintTooltip) -> Self {
        Self {
            tooltip,
            actions: ButtonEvents::default(),
        }
    }

    pub fn tooltip(&self) -> &LintTooltip {
        &self.tooltip
    }

    /// Create a body hover result above the captured segment. Dispatch it
    /// against the state used for the lookup. Keep this plan for the returned
    /// section ID while that section is active. Use View's current section
    /// for placement, not the captured range. Edits can map the section
    /// without changing its ID, rows, or button event state.
    pub fn show(&self) -> (TooltipId, StateEffect) {
        let tooltip = self.section();
        let id = tooltip.id();
        (
            id,
            LINT_HOVER
                .show(vec![tooltip], None)
                .expect("one lint section"),
        )
    }

    /// Publish these rows through the lossless View session only if its lint
    /// request is current. Keep the plan by section ID after the accepted
    /// dispatch. Use `HoverSession::complete` with no sections on a miss.
    pub fn complete(
        &self,
        state: &EditorState,
        session: &mut HoverSession,
        request: HoverRequest,
    ) -> Option<(TooltipId, StateEffect)> {
        if request.source != LINT_HOVER.id() {
            return None;
        }
        let section = self.section();
        let id = section.id();
        session
            .complete(state, request, vec![section])
            .map(|effect| (id, effect))
    }

    fn section(&self) -> Tooltip {
        let mut tooltip = Tooltip::new(self.tooltip.range.start);
        tooltip.end = Some(self.tooltip.range.end);
        tooltip.above = true;
        tooltip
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

    /// Plan the selected button's state-only action against the current state. The host
    /// prevents the default event and applies the plan if permitted. Use one
    /// plan for the lifetime of the rendered buttons and monotonic event times.
    /// Events on one button less than 100 ms apart do not repeat the action.
    /// A stale or newly synthesized row with no current marker cannot act.
    /// Retained rows use their current endpoints in stored marker layer order.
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

/// Find a body tooltip and bind its rendered rows to their diagnostic identities.
pub fn plan_lint_tooltip_at(
    state: &EditorState,
    position: usize,
    side: Assoc,
) -> Result<Option<LintTooltipPlan>, EditError> {
    Ok(lint_tooltip_at(state, position, side)?.map(LintTooltipPlan::new))
}

/// Find the first marker at an offset in layer order. The side chooses the
/// adjacent range at an edge. A point can match on either side. An offset
/// inside a surrogate pair is valid.
pub fn lint_tooltip_at(
    state: &EditorState,
    position: usize,
    side: Assoc,
) -> Result<Option<LintTooltip>, EditError> {
    if position > state.text().len() {
        return Err(EditError::InvalidRange);
    }
    let Some(batch) = state.field(&BATCH)? else {
        return Ok(None);
    };
    let (from, to) = match side {
        Assoc::Before => (position.saturating_sub(1), position),
        Assoc::After => (position, position.saturating_add(1)),
    };
    let mut found = None;
    batch.markers.between(from, to, |mark| {
        let inside = (mark.from..=mark.to).contains(&position);
        let on_side = mark.from == mark.to
            || ((position > mark.from || side == Assoc::After)
                && (position < mark.to || side == Assoc::Before));
        if inside && on_side {
            found = Some((mark.from..mark.to, mark.value.diagnostics().to_vec()));
            false
        } else {
            true
        }
    });
    let Some((range, diagnostics)) = found else {
        return Ok(None);
    };
    let inputs = state.facet(&CONFIG)?;
    let filters = inputs.iter().filter_map(|input| match input {
        Input::TooltipFilter(filter) => Some(filter),
        _ => None,
    });
    let diagnostics =
        combine_callbacks(filters).fold(diagnostics, |list, filter| filter(list, state));
    Ok(Some(LintTooltip { range, diagnostics }))
}
