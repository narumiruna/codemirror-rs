//! Publish the stock SQL initial viewport, then resume on accepted view wakes.
use super::{
    Output, SqlDonorSelection, SqlLanguage, SqlOwnedJob, SqlRangeParseOutput, SqlUnitSyntax,
    sql_syntax_utf16,
};
use crate::{
    ConfigurationError, EditError,
    language::unit_language::viewport::{
        Publication, Revision,
        clock::ClockScheduler,
        scheduler::{IdleStep, IdleWork, ScheduledViewport, Status},
    },
    utf16::{ChangeDesc, EditorState, StateEffectType, StateUpdate, Text, TransactionPlan},
    view::utf16::{EditorView, PluginContext, ViewUpdate},
};
use codemirror_language::utf16::parse_worker::{IdleParser, ParseWorker};
use std::{
    fmt,
    sync::{Arc, LazyLock, Mutex},
};

pub use crate::language::unit_language::viewport::clock::Clock as SqlIdleClock;

type Now = Arc<dyn Fn() -> u64 + Send + Sync>;
static CLOCK: LazyLock<crate::utf16::Facet<Now, Now>> = LazyLock::new(|| {
    let origin = std::time::Instant::now();
    let default: Now = Arc::new(move || origin.elapsed().as_millis() as u64);
    crate::utf16::Facet::new(move |values: &[&Now]| {
        values.first().copied().unwrap_or(&default).clone()
    })
});

/// Supply the monotonic clock for the stock 20 ms initialization and edit slices.
pub fn sql_parse_clock_utf16(
    now: impl Fn() -> u64 + Send + Sync + 'static,
) -> crate::utf16::Extension {
    CLOCK.of(Arc::new(now))
}

pub(super) struct Hosted {
    pub stage: Stage,
    revision: Arc<Revision>,
    work: Arc<Mutex<Work>>,
}
#[derive(Clone)]
pub(super) struct Stage {
    pub publication: Arc<SqlRangeParseOutput>,
    pub target: usize,
}
struct Work {
    stage: Stage,
    live: Option<SqlOwnedJob>,
}

impl Hosted {
    // ParseContext.changes saves its fragments before takeTree. The edit
    // target uses the frontier after takeTree. Do not mutate the public tree.
    fn take_tree(&self) -> Result<Stage, ConfigurationError> {
        let mut work = self.work.lock().unwrap();
        if work
            .live
            .as_ref()
            .is_some_and(|j| j.position() >= work.stage.target)
        {
            let mut job = work.live.take().unwrap();
            drop(work);
            let (target, out) = job.take_tree().map_err(ConfigurationError::StrictSyntax)?;
            work = self.work.lock().unwrap();
            work.stage = Stage {
                target,
                publication: Arc::new(out),
            };
        }
        Ok(work.stage.clone())
    }
}
impl fmt::Debug for Hosted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hosted")
            .field("target", &self.stage.target)
            .finish_non_exhaustive()
    }
}
static PUBLISH: LazyLock<StateEffectType<Publication<SqlUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);
fn coverage(s: &SqlUnitSyntax) -> (usize, bool) {
    (s.parsed_to(), s.parsed_to() == s.text.len())
}

pub(super) fn adopt<'a>(
    old: &Arc<SqlUnitSyntax>,
    update: &'a StateUpdate<'_>,
) -> Option<&'a Arc<SqlUnitSyntax>> {
    Publication::newest(
        &PUBLISH,
        &old.hosted()?.revision,
        Some(old),
        update,
        coverage,
    )
}

fn start(
    language: &SqlLanguage,
    strict: bool,
    text: &Text,
    target: usize,
    previous: Option<(&Stage, Option<&ChangeDesc>)>,
) -> Result<SqlOwnedJob, ConfigurationError> {
    let mut maps = Vec::new();
    let mut donors = Vec::new();
    if let Some((old, changes)) = previous {
        let len = changes.map_or(text.len(), ChangeDesc::length);
        let end = old.publication.tree.root().range().end.min(len);
        let partial = old.target < len;
        if let Some(changes) = changes {
            for (a, b, last) in crate::language::body_fragments::unchanged_gaps(changes) {
                let to = a.end.min(end);
                if a.start < to {
                    // addTree starts this fragment at zero. applyChanges opens
                    // the left edge after any edit and the right before one.
                    maps.push((
                        (a.start..to, b.start..b.start + (to - a.start)),
                        a.start != 0 || b.start != 0,
                        partial || !last,
                    ));
                }
            }
        } else if end != 0 {
            maps.push(((0..end, 0..end), false, partial));
        }
        donors.extend(maps.iter().map(|(map, left, right)| {
            SqlDonorSelection::interval(&old.publication, map, *left, *right)
        }));
    }
    SqlOwnedJob::start(
        language,
        text.to_units().into(),
        std::iter::once(0..text.len()).collect(),
        strict,
        &donors,
        (target < text.len()).then_some(target),
    )
    .map_err(ConfigurationError::StrictSyntax)
}

fn snapshot(
    language: SqlLanguage,
    strict: bool,
    text: &Text,
    stage: Stage,
    revision: Arc<Revision>,
    work: Arc<Mutex<Work>>,
) -> Arc<SqlUnitSyntax> {
    Arc::new(SqlUnitSyntax {
        language,
        strict,
        text: text.clone(),
        output: Output::Hosted(Hosted {
            stage,
            revision,
            work,
        }),
    })
}

pub(super) fn parse(
    language: SqlLanguage,
    strict: bool,
    state: &crate::utf16::StateContext<'_>,
    previous: Option<(&SqlUnitSyntax, &ChangeDesc)>,
) -> Result<Arc<SqlUnitSyntax>, ConfigurationError> {
    let text = state.text();
    let (target, revision, previous) = if let Some((old, changes)) = previous {
        let h = old.hosted().unwrap();
        let donor = h.work.lock().unwrap().stage.clone();
        let through = h.take_tree()?.target;
        (
            h.revision.edit_target(changes, through),
            h.revision.changed(changes),
            Some((donor, changes)),
        )
    } else {
        (
            crate::view::INITIAL_PARSE_UNITS.min(text.len()),
            Arc::default(),
            None,
        )
    };
    let now = state.facet(&CLOCK)?;
    let deadline = now().saturating_add(20);
    let mut job = start(
        &language,
        strict,
        text,
        target,
        previous.as_ref().map(|(old, c)| (old, Some(*c))),
    )?;
    let mut completed: Option<Stage> = None;
    let mut remaining = text.len().saturating_mul(8).saturating_add(4096);
    let (stage, live) = loop {
        if remaining == 0 {
            return Err(ConfigurationError::StrictSyntax(
                crate::language::lezer::ParseError::LimitExceeded {
                    offset: job.position(),
                },
            ));
        }
        remaining -= 1;
        if let Some(out) = job.run(1).map_err(ConfigurationError::StrictSyntax)?.1 {
            let stage = Stage {
                target: job.stop().unwrap_or(text.len()),
                publication: Arc::new(out),
            };
            if stage.target >= target {
                break (stage, None);
            }
            // A wrapper closed the parser before the requested coverage. The
            // next parser in this work call starts with the stopped fragment.
            job = start(&language, strict, text, text.len(), Some((&stage, None)))?;
            completed = Some(stage);
        }
        if now() > deadline {
            if let Some(stage) = completed.take()
                && job.position() < stage.target
            {
                break (stage, Some(job));
            }
            let (target, out) = job.take_tree().map_err(ConfigurationError::StrictSyntax)?;
            break (
                Stage {
                    target,
                    publication: Arc::new(out),
                },
                None,
            );
        }
    };
    let work = Arc::new(Mutex::new(Work {
        stage: stage.clone(),
        live,
    }));
    Ok(snapshot(language, strict, text, stage, revision, work))
}

#[derive(Default)]
struct Viewport {
    ready: Option<Arc<SqlUnitSyntax>>,
}
impl ScheduledViewport for Viewport {
    type Error = EditError;
    fn status(&self, state: &EditorState) -> Result<Option<Status>, EditError> {
        let Some(s) = sql_syntax_utf16(state)? else {
            return Ok(None);
        };
        Ok(s.hosted().map(|h| Status {
            revision: h.revision.clone(),
            published: Some(coverage(&s)),
            ready: self
                .ready
                .as_ref()
                .filter(|r| Arc::ptr_eq(&r.hosted().unwrap().revision, &h.revision))
                .map(|s| coverage(s)),
        }))
    }
    fn ensure_target(
        &mut self,
        state: &EditorState,
        target: usize,
        rounds: usize,
    ) -> Result<(usize, bool), EditError> {
        let old = sql_syntax_utf16(state)?.expect("active SQL worker");
        let h = old.hosted().expect("hosted SQL");
        let (donor, live) = {
            let mut work = h.work.lock().unwrap();
            (work.stage.clone(), work.live.take())
        };
        if donor.target >= target {
            if donor.target > old.parsed_to() {
                self.ready = Some(snapshot(
                    old.language.clone(),
                    old.strict,
                    state.text(),
                    donor,
                    h.revision.clone(),
                    h.work.clone(),
                ));
            }
            h.work.lock().unwrap().live = live;
            return Ok((0, true));
        }
        let mut job = match live {
            Some(job) => job,
            None => start(
                &old.language,
                old.strict,
                state.text(),
                target,
                Some((&donor, None)),
            )?,
        };
        job.restrict(target, state.text().len());
        let end = job.stop().unwrap_or(state.text().len());
        let (used, out) = job.run(rounds).map_err(ConfigurationError::StrictSyntax)?;
        if let Some(out) = out {
            let stage = Stage {
                target: end,
                publication: Arc::new(out),
            };
            h.work.lock().unwrap().stage = stage.clone();
            if end >= target {
                self.ready = Some(snapshot(
                    old.language.clone(),
                    old.strict,
                    state.text(),
                    stage,
                    h.revision.clone(),
                    h.work.clone(),
                ));
            }
            Ok((used, end >= target))
        } else {
            h.work.lock().unwrap().live = Some(job);
            Ok((used, false))
        }
    }
    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        let (Some(old), Some(next)) = (sql_syntax_utf16(state)?, self.ready.as_ref()) else {
            return Ok(None);
        };
        Publication::plan(
            &PUBLISH,
            (&next.hosted().unwrap().revision, next),
            (old.hosted().map(|h| &h.revision), Some(&old)),
            state.text().len(),
            coverage,
        )
    }
}

/// View-owned SQL parser. Each idle ticket belongs to one source revision.
pub struct SqlParseWorker {
    paused: bool,
    scheduler: ClockScheduler<Viewport>,
    revision: Option<Arc<Revision>>,
}
pub struct SqlIdleTicket(IdleWork, Arc<Revision>);
impl SqlParseWorker {
    fn for_state(state: &EditorState, end: usize) -> Result<Self, EditError> {
        Ok(Self {
            paused: false,
            scheduler: ClockScheduler::for_view(state, end)?,
            revision: Self::revision(state)?,
        })
    }
    fn revision(state: &EditorState) -> Result<Option<Arc<Revision>>, EditError> {
        Ok(sql_syntax_utf16(state)?.and_then(|s| s.hosted().map(|h| h.revision.clone())))
    }
}
impl IdleParser for SqlParseWorker {
    type Ticket = SqlIdleTicket;
    type Step = IdleStep;
    type Clock<'a> = SqlIdleClock<'a>;
    type Error = EditError;
    fn from_context(ctx: PluginContext<'_>) -> Result<Option<Self>, EditError> {
        Self::for_state(ctx.state, ctx.viewport.interval().end).map(Some)
    }
    fn bind(view: &EditorView) -> Result<Self, EditError> {
        Self::for_state(view.state(), view.viewport().interval().end)
    }
    fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        let revision = Self::revision(update.state())?;
        if self.paused
            && (update.doc_changed()
                || update.selection_set()
                || update.focus_changed() && update.focused()
                || !self
                    .revision
                    .as_ref()
                    .zip(revision.as_ref())
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                || sql_syntax_utf16(update.state())?
                    .is_some_and(|s| s.parsed_to() < update.viewport().interval().end))
        {
            self.paused = false;
        }
        self.revision = revision;
        self.scheduler.update(update)
    }
    fn pending(&self) -> Option<Self::Ticket> {
        if self.paused {
            return None;
        }
        Some(SqlIdleTicket(
            self.scheduler.idle_work()?,
            self.revision.clone()?,
        ))
    }
    fn run(
        &mut self,
        view: &mut EditorView,
        ticket: &Self::Ticket,
        rounds: usize,
        clock: SqlIdleClock<'_>,
    ) -> Result<Option<IdleStep>, EditError> {
        if self.paused
            || !self
                .revision
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(r, &ticket.1))
        {
            return Ok(None);
        }
        let mut depleted = false;
        let step =
            self.scheduler
                .run_idle(view, &ticket.0, clock, |slice, vp, state, target| {
                    let ((_, done), used, exhausted) =
                        slice.run(rounds, |n| vp.ensure_target(state, target, n), |step| *step)?;
                    depleted = exhausted;
                    if exhausted && !done {
                        let old = sql_syntax_utf16(state)?.expect("SQL worker");
                        let h = old.hosted().unwrap();
                        let stage = h.take_tree()?;
                        if stage.target > old.parsed_to() {
                            vp.ready = Some(snapshot(
                                old.language.clone(),
                                old.strict,
                                state.text(),
                                stage,
                                h.revision.clone(),
                                h.work.clone(),
                            ));
                        }
                    }
                    Ok((used, done))
                })?;
        // The package does not request another idle wake with an empty time
        // pool, unless the publication's view update still needs visible text.
        if depleted {
            self.paused = sql_syntax_utf16(view.state())?
                .is_some_and(|s| s.parsed_to() >= view.viewport().interval().end);
        }
        Ok(step)
    }
}

/// Poll and deliver SQL parser wakes after installation of the stock SQL bundle.
pub fn sql_parse_worker_utf16() -> &'static ParseWorker<SqlParseWorker> {
    static WORKER: LazyLock<ParseWorker<SqlParseWorker>> = LazyLock::new(ParseWorker::default);
    &WORKER
}
