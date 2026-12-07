use codemirror_view::view::utf16::{EditorView, ViewUpdate};

use crate::{EditError, language::unit_language::viewport::clock::ClockScheduler};

use super::{YamlUnitIdleStep, YamlUnitIdleWork, YamlUnitViewport, YamlUnitViewportError};

pub use crate::language::unit_language::viewport::clock::Clock as YamlUnitIdleClock;

/// Opt-in host-clock scheduling for the lossless YAML viewport.
///
/// Use one scheduler per view with either YAML viewport attachment. Forward
/// each accepted external update, including focus and geometry reports. Rebuild
/// the scheduler if the host replaces the view state. The host delivers idle
/// wakes and sets their live-round quotas.
///
/// The first eligible wake starts a 30-second window with a 3,000 ms pool.
/// After expiry, only a focused wake renews the pool. A blurred wake can use
/// time that remains. A focused update that changes text or sets a selection
/// adds 50 ms once. Detachment resets the pool.
pub struct YamlUnitClockScheduler(pub(in crate::language) ClockScheduler<YamlUnitViewport>);

impl YamlUnitClockScheduler {
    /// Bind to the accepted view and report initial work without parsing.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        ClockScheduler::new(view).map(Self)
    }

    /// Observe an accepted external update. Do not forward this scheduler's
    /// own publication update: it already observes it.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Return the pending wake ticket. An empty pool can still block delivery.
    pub fn idle_work(&self) -> Option<YamlUnitIdleWork> {
        self.0.idle_work()
    }

    /// Consume one wake, with a limit of `rounds` live parser rounds. Stale
    /// tickets and unobserved revisions do not read the clock. A blocked wake
    /// consumes the ticket without parsing.
    ///
    /// A slice stops after an incomplete round if input is pending or elapsed
    /// time exceeds its limit. The limit is the smaller of 100 ms and the
    /// remaining pool. Without an input check, use an additional idle deadline
    /// limit of the greater of 25 ms and the reported time less 5 ms.
    ///
    /// The timed attachment closes at the live position on exhaustion and
    /// restarts from physical fragments. In a round-based attachment,
    /// if live work exhausts the pool, stage only a cutoff strictly behind
    /// the frontier that increases coverage. Staging and dispatch on exhaustion
    /// do not debit the pool. Keep the live job even if strict staging fails.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &YamlUnitIdleWork,
        rounds: usize,
        clock: YamlUnitIdleClock<'_>,
    ) -> Result<Option<YamlUnitIdleStep>, YamlUnitViewportError> {
        self.0
            .run_idle(view, work, clock, |slice, viewport, state, target| {
                if let Some(a) =
                    crate::language::yaml::frontmatter_language::utf16::worker::installed(state)?
                {
                    return a
                        .idle(target, rounds, slice)
                        .map_err(YamlUnitViewportError::Parse);
                }
                if let Some(cx) = super::attachment(state)
                    .map_err(EditError::from)?
                    .and_then(|v| v.timed.clone())
                {
                    return cx
                        .idle(target, rounds, slice)
                        .map_err(YamlUnitViewportError::Parse);
                }
                viewport
                    .ensure_with(state, target, |job, covered| {
                        let (mut step, used, exhausted) = slice.run(
                            rounds,
                            |quota| job.advance_viewport(target, quota),
                            |step| (step.rounds, step.output.is_some()),
                        )?;
                        step.rounds = used;
                        if exhausted {
                            job.stage_exhausted(&mut step, covered)?;
                        }
                        Ok(step)
                    })
                    .map(|(used, tree)| (used, tree.is_some_and(|tree| tree.covers(target))))
            })
    }
}
