//! Schedule one mixed worker per view. A ready tree remains private until
//! the accepted state transaction adopts every layer for the same revision.
use super::{
    TemplateMixedError, TemplateMixedUnitWorker,
    attachment::{PUBLISH, Ready, installed},
};
use crate::{
    ConfigurationError, EditError,
    language::unit_language::viewport::{
        Publication, Revision,
        clock::{ClockScheduler, Window},
        scheduler::{IdleStep, IdleWork, ScheduledViewport, Status},
    },
    utf16::{EditorState, Extension, TransactionPlan},
    view::utf16::{EditorView, PluginContext, ViewUpdate},
};
use codemirror_language::utf16::parse_worker::{IdleParser, ParseWorker};
use std::{
    sync::{Arc, LazyLock, Mutex},
    time::Instant,
};

pub use crate::language::unit_language::viewport::clock::Clock as TemplateIdleClock;

#[derive(Default)]
struct Viewport {
    work: TemplateMixedUnitWorker,
    ready: Option<(Arc<Revision>, Arc<Ready>)>,
}
impl ScheduledViewport for Viewport {
    type Error = EditError;
    fn status(&self, state: &EditorState) -> Result<Option<Status>, EditError> {
        Ok(installed(state)?.filter(|a| a.stock).map(|a| Status {
            published: a.published.as_ref().map(|p| p.coverage),
            ready: self
                .ready
                .as_ref()
                .filter(|(r, _)| Arc::ptr_eq(r, &a.revision))
                .map(|(_, p)| p.coverage),
            revision: a.revision.clone(),
        }))
    }
    fn ensure_target(
        &mut self,
        state: &EditorState,
        target: usize,
        rounds: usize,
    ) -> Result<(usize, bool), EditError> {
        self.ensure_with(state, target, |job| job.advance_budget(rounds))
    }
    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        let (Some((r, p)), Some(a)) = (&self.ready, installed(state)?) else {
            return Ok(None);
        };
        Publication::plan(
            &PUBLISH,
            (r, p),
            (Some(&a.revision), a.published.as_ref()),
            state.text().len(),
            |p| p.coverage,
        )
    }
}
impl Viewport {
    fn ensure_with(
        &mut self,
        state: &EditorState,
        target: usize,
        advance: impl FnOnce(
            &mut super::TemplateMixedUnitJob,
        )
            -> Result<(usize, Option<Vec<super::MountedLayer>>), TemplateMixedError>,
    ) -> Result<(usize, bool), EditError> {
        let Some(a) = installed(state)?.filter(|a| a.stock) else {
            return Ok((0, false));
        };
        self.ready = None;
        let job = self.work.job(&a, state, target);
        job.reuse = a.candidates.clone();
        let (used, layers) = advance(job)
            .inspect_err(|_| self.work = TemplateMixedUnitWorker::default())
            .map_err(|e| match e {
                TemplateMixedError::State(e) => e,
                TemplateMixedError::Parse(e) => ConfigurationError::StrictSyntax(e),
                TemplateMixedError::SynchronousMount { .. } => {
                    unreachable!("stock workers have only bounded parsers")
                }
            })?;
        if let Some(layers) = layers {
            self.ready = Some((
                a.revision.clone(),
                a.config.staged(state.text(), layers, target)?,
            ));
        }
        Ok((used, self.ready.is_some()))
    }
}

/// View-owned parser for stock Angular, Vue, Jinja, Liquid and PHP support.
pub struct TemplateViewWorker {
    scheduler: ClockScheduler<Viewport>,
    revision: Arc<Revision>,
    window: Arc<Mutex<Window>>,
}
impl TemplateViewWorker {
    pub(in crate::language) fn hosted(
        state: &EditorState,
        end: usize,
        previous: Option<(Arc<Revision>, bool)>,
        input: bool,
        window: Arc<Mutex<Window>>,
    ) -> Result<Self, EditError> {
        let revision = Self::revision(state)?.expect("active template binding");
        Ok(Self {
            scheduler: ClockScheduler::hosted(state, end, previous, input, window.clone())?,
            revision,
            window,
        })
    }
    pub(in crate::language) fn revision(
        state: &EditorState,
    ) -> Result<Option<Arc<Revision>>, EditError> {
        Ok(installed(state)?
            .filter(|a| a.stock)
            .map(|a| a.revision.clone()))
    }
}
/// A single delivery for one view and one source/parser revision.
pub struct TemplateViewTicket(IdleWork, Arc<Revision>);
impl IdleParser for TemplateViewWorker {
    type Ticket = TemplateViewTicket;
    type Step = IdleStep;
    type Clock<'a> = TemplateIdleClock<'a>;
    type Error = EditError;
    fn from_context(ctx: PluginContext<'_>) -> Result<Option<Self>, EditError> {
        Self::hosted(
            ctx.state,
            ctx.viewport.interval().end,
            None,
            false,
            Arc::default(),
        )
        .map(Some)
    }
    fn bind(view: &EditorView) -> Result<Self, EditError> {
        Self::hosted(
            view.state(),
            view.viewport().interval().end,
            None,
            false,
            Arc::default(),
        )
    }
    fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        if Self::revision(update.state())?.is_some_and(|r| !Arc::ptr_eq(&self.revision, &r)) {
            *self = Self::hosted(
                update.state(),
                update.viewport().interval().end,
                Some((self.revision.clone(), self.scheduler.idle_work().is_some())),
                crate::language::unit_language::viewport::scheduler::wake_input(update),
                self.window.clone(),
            )?;
        }
        self.scheduler.update(update)
    }
    fn pending(&self) -> Option<Self::Ticket> {
        Some(TemplateViewTicket(
            self.scheduler.idle_work()?,
            self.revision.clone(),
        ))
    }
    fn run(
        &mut self,
        view: &mut EditorView,
        ticket: &Self::Ticket,
        rounds: usize,
        clock: TemplateIdleClock<'_>,
    ) -> Result<Option<IdleStep>, EditError> {
        if !Arc::ptr_eq(&self.revision, &ticket.1) {
            return Ok(None);
        }
        self.scheduler
            .run_idle(view, &ticket.0, clock, |slice, viewport, state, target| {
                viewport.ensure_with(state, target, |job| {
                    let ((_, output), used, _) = slice.run(
                        rounds,
                        |quota| job.advance_budget(quota),
                        |(used, layers)| (*used, layers.is_some()),
                    )?;
                    Ok((used, output))
                })
            })
    }
}
/// Host delivery for the single installed parser. Both delivery methods use
/// the same pending ticket, live job and view time budget.
pub struct TemplateViewDelivery(ParseWorker<TemplateViewWorker>);
impl TemplateViewDelivery {
    pub fn pending(&self, view: &EditorView) -> Result<Option<TemplateViewTicket>, EditError> {
        self.0.pending(view)
    }
    pub fn with_syntax(&self, extension: Extension) -> Extension {
        self.0.with_syntax(extension)
    }
    /// Deliver a wake with a monotonic clock and no input/deadline signal.
    pub fn run(
        &self,
        view: &mut EditorView,
        ticket: &TemplateViewTicket,
        rounds: usize,
        _: (),
    ) -> Result<Option<IdleStep>, EditError> {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        self.run_timed(
            view,
            ticket,
            rounds,
            TemplateIdleClock {
                now_ms: &mut || START.elapsed().as_millis() as u64,
                time_remaining_ms: None,
                input_pending: None,
            },
        )
    }
    /// Use the host's clock and idle deadline, or its input-pending signal.
    /// Keep one clock time base across all deliveries for this view.
    pub fn run_timed(
        &self,
        view: &mut EditorView,
        ticket: &TemplateViewTicket,
        rounds: usize,
        clock: TemplateIdleClock<'_>,
    ) -> Result<Option<IdleStep>, EditError> {
        self.0.run(view, ticket, rounds, clock)
    }
}
/// Poll and deliver idle work for the parser already installed by the stock factory.
pub fn template_view_worker_utf16() -> &'static TemplateViewDelivery {
    static WORKER: LazyLock<TemplateViewDelivery> =
        LazyLock::new(|| TemplateViewDelivery(crate::language::hosted_parse::template_handle()));
    &WORKER
}
