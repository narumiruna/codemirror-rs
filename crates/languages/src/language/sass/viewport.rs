use std::sync::Arc;

use codemirror_view::view::utf16::{EditorView, ViewUpdate};

pub use crate::language::unit_language::viewport::{
    clock::Clock as SassUnitIdleClock,
    scheduler::{IdleStep as SassUnitIdleStep, IdleWork as SassUnitIdleWork},
};
use crate::{
    ConfigurationError, EditError,
    language::{
        lezer::{LrParseStep, LrUnitParseJob, ParseError},
        unit_language::viewport::{
            Publication, Revision,
            clock::ClockScheduler,
            scheduler::{ScheduledViewport, Status},
        },
    },
    utf16::{EditorState, Text, Transaction, TransactionPlan},
};

use super::{
    SassLanguage, SassUnitSyntax,
    unit_syntax::{PUBLISH, attachment},
};

pub(super) fn parse_prefix(
    language: &SassLanguage,
    text: &Text,
    target: usize,
    rounds: usize,
    previous: Option<(
        &Arc<crate::language::lezer::session::UnitPrefix>,
        &crate::utf16::ChangeDesc,
    )>,
) -> Result<Option<Arc<SassUnitSyntax>>, ConfigurationError> {
    let mut job = language.viewport_job(text.to_units());
    let seed = job.resume_published(previous);
    let output = job
        .advance_prefix(target, rounds)
        .map_err(ConfigurationError::StrictSyntax)?;
    Ok(output.map(|output| {
        Arc::new(SassUnitSyntax::from_tree(
            language.clone(),
            text,
            output.tree,
            output.parsed_to,
            output.complete,
            job.unit_prefix().or(seed),
        ))
    }))
}

/// Failure to parse, stage, or publish a Sass snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SassUnitViewportError {
    Parse(ParseError),
    State(EditError),
}

impl From<EditError> for SassUnitViewportError {
    fn from(error: EditError) -> Self {
        Self::State(error)
    }
}

/// Manual work for an opt-in lossless Sass viewport. Use one worker per
/// editor and pass its current state to every call.
#[derive(Default)]
pub struct SassUnitViewport {
    binding: Option<Binding>,
}

struct Binding {
    revision: Arc<Revision>,
    job: LrUnitParseJob,
    ready: Option<Arc<SassUnitSyntax>>,
    error: Option<ParseError>,
}

impl SassUnitViewport {
    fn ready(&self, revision: &Arc<Revision>) -> Option<&Arc<SassUnitSyntax>> {
        self.binding
            .as_ref()
            .filter(|live| Arc::ptr_eq(revision, &live.revision))
            .and_then(|live| live.ready.as_ref())
    }

    /// Check ready or published coverage without running the parser. Coverage
    /// excludes token overrun and requires a complete tree at EOF. Returns
    /// false if this state has no active Sass viewport attachment.
    pub fn available(&self, state: &EditorState, upto: usize) -> Result<bool, EditError> {
        let Some(value) = attachment(state)? else {
            return Ok(false);
        };
        let Some(revision) = &value.revision else {
            return Ok(false);
        };
        if let Some(cx) = &value.timed {
            return Ok(cx.ready().is_some_and(|s| s.covers(upto)));
        }
        Ok(self
            .ready(revision)
            .into_iter()
            .chain(value.syntax.iter())
            .any(|out| out.covers(upto)))
    }

    /// Run at most `rounds` live rounds without publishing. Return the rounds
    /// used and any tree that covers `upto`. Targets need not increase. A round
    /// can scan a full token. Input setup and staging are outside the quota.
    /// A target beyond EOF does no work. Live errors are kept for the current
    /// revision without clearing earlier coverage. Staging errors are not kept.
    /// An adjacent edit can retain a verified live frontier, or the first
    /// eligible staged prefix of a completed job. Ready trees are not reused.
    pub fn ensure(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Arc<SassUnitSyntax>>), SassUnitViewportError> {
        if let Some(cx) = attachment(state)
            .map_err(EditError::from)?
            .as_ref()
            .and_then(|v| v.timed.as_ref())
        {
            if upto > state.text().len() {
                return Ok((0, None));
            }
            return cx
                .ensure(upto, rounds)
                .map_err(SassUnitViewportError::Parse);
        }
        self.ensure_with(state, upto, |job, _| job.advance_viewport(upto, rounds))
    }

    fn ensure_with(
        &mut self,
        state: &EditorState,
        upto: usize,
        advance: impl FnOnce(&mut LrUnitParseJob, usize) -> Result<LrParseStep, ParseError>,
    ) -> Result<(usize, Option<Arc<SassUnitSyntax>>), SassUnitViewportError> {
        let value = attachment(state).map_err(EditError::from)?;
        let Some((value, revision)) = value.as_ref().and_then(|v| Some((v, v.revision.as_ref()?)))
        else {
            self.binding = None;
            return Ok((0, None));
        };
        if upto > state.text().len() {
            return Ok((0, None));
        }
        if self
            .binding
            .as_ref()
            .is_none_or(|live| !Arc::ptr_eq(&live.revision, revision))
        {
            if let Some(out) = value.syntax.as_ref().filter(|out| out.covers(upto)) {
                return Ok((0, Some(out.clone())));
            }
            let retained = self.binding.take().and_then(|mut live| {
                let edits = revision.changes_from(&live.revision)?;
                let (first, _) = edits.changed_ranges().next()?;
                live.job
                    .rebind_unread_tail(state.text().to_units(), first.start)
                    .then_some(live.job)
            });
            self.binding = Some(Binding {
                revision: revision.clone(),
                job: retained.unwrap_or_else(|| {
                    value
                        .language
                        .viewport_job(state.text().to_units())
                        .with_completed_prefix()
                }),
                ready: None,
                error: None,
            });
        }
        let live = self.binding.as_mut().expect("bound Sass viewport");
        let snapshots = || live.ready.iter().chain(value.syntax.iter());
        if let Some(out) = snapshots()
            .filter(|out| out.covers(upto))
            .max_by_key(|out| out.coverage())
        {
            return Ok((0, Some(out.clone())));
        }
        if let Some(error) = live.error {
            return Err(SassUnitViewportError::Parse(error));
        }
        let covered = snapshots().map(|out| out.parsed_to()).max().unwrap_or(0);
        let step = advance(&mut live.job, covered).map_err(|error| {
            // Staging on a fork can fail without ending live work.
            if !live.job.is_live() {
                live.error = Some(error);
            }
            SassUnitViewportError::Parse(error)
        })?;
        let syntax = step.output.map(|out| {
            Arc::new(SassUnitSyntax::from_tree(
                value.language.clone(),
                state.text(),
                out.tree,
                out.parsed_to,
                out.complete,
                live.job
                    .unit_prefix()
                    .or_else(|| live.ready.as_ref().and_then(|s| s.prefix.clone()))
                    .or_else(|| value.syntax.as_ref().and_then(|s| s.prefix.clone())),
            ))
        });
        if syntax.is_some() {
            live.ready.clone_from(&syntax);
        }
        Ok((step.rounds, syntax))
    }

    /// Plan adoption of a newer ready tree. A selection update can carry
    /// this effect, but an edit or parser replacement invalidates it.
    pub fn publication_plan(
        &self,
        state: &EditorState,
    ) -> Result<Option<TransactionPlan>, EditError> {
        if let Some(value) = attachment(state)?
            && let Some(cx) = &value.timed
            && let Some(syntax) = cx.ready()
            && let Some(revision) = &value.revision
        {
            return Publication::plan(
                &PUBLISH,
                (revision, &syntax),
                (Some(revision), value.syntax.as_ref()),
                state.text().len(),
                SassUnitSyntax::coverage,
            );
        }
        let Some(live) = &self.binding else {
            return Ok(None);
        };
        let Some(syntax) = &live.ready else {
            return Ok(None);
        };
        let Some(value) = attachment(state)? else {
            return Ok(None);
        };
        Publication::plan(
            &PUBLISH,
            (&live.revision, syntax),
            (value.revision.as_ref(), value.syntax.as_ref()),
            state.text().len(),
            SassUnitSyntax::coverage,
        )
    }

    /// Ensure coverage and build an update for a newer ready tree. The caller
    /// must adopt the returned state. This runs state fields, not transaction hooks.
    pub fn force(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Transaction>, SassUnitViewportError> {
        if self.ensure(state, upto, rounds)?.1.is_none() {
            return Ok(None);
        }
        Ok(self
            .publication_plan(state)?
            .map(|plan| plan.apply(state))
            .transpose()?)
    }
}

impl ScheduledViewport for SassUnitViewport {
    type Error = SassUnitViewportError;

    fn status(&self, state: &EditorState) -> Result<Option<Status>, EditError> {
        Ok(attachment(state)?.and_then(|value| {
            let revision = value.revision.clone()?;
            Some(Status {
                ready: value
                    .timed
                    .as_ref()
                    .and_then(|cx| cx.ready())
                    .map(|s| s.coverage())
                    .or_else(|| self.ready(&revision).map(|s| s.coverage())),
                published: value.syntax.as_ref().map(|s| s.coverage()),
                revision,
            })
        }))
    }

    fn ensure_target(
        &mut self,
        state: &EditorState,
        target: usize,
        rounds: usize,
    ) -> Result<(usize, bool), Self::Error> {
        self.ensure(state, target, rounds)
            .map(|(used, syntax)| (used, syntax.is_some()))
    }

    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        self.publication_plan(state)
    }
}

/// Host-clock scheduling for an opt-in lossless Sass viewport. Forward each
/// accepted external update, including focus and geometry, and deliver pending
/// idle wakes. Use a new scheduler if the host replaces the view state.
pub struct SassUnitClockScheduler(pub(in crate::language) ClockScheduler<SassUnitViewport>);

impl SassUnitClockScheduler {
    /// Bind to a view and report initial work without parsing.
    pub fn new(view: &EditorView) -> Result<Self, EditError> {
        ClockScheduler::new(view).map(Self)
    }

    /// Observe an accepted external update. Do not forward the scheduler's own dispatch.
    pub fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }

    /// Return the current wake ticket, if any.
    pub fn idle_work(&self) -> Option<SassUnitIdleWork> {
        self.0.idle_work()
    }

    /// Consume one wake with the host's signals and live-round quota. Use the
    /// shared 3,000 ms pool, 30-second window and at most 100 ms per slice.
    /// When the pool runs out, stage behind the live frontier if that extends
    /// coverage. Stale tickets do not run parser work or read the clock.
    pub fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &SassUnitIdleWork,
        rounds: usize,
        clock: SassUnitIdleClock<'_>,
    ) -> Result<Option<SassUnitIdleStep>, SassUnitViewportError> {
        self.0
            .run_idle(view, work, clock, |slice, viewport, state, target| {
                if let Some(cx) = attachment(state)
                    .map_err(EditError::from)?
                    .as_ref()
                    .and_then(|v| v.timed.as_ref())
                {
                    return cx
                        .idle(target, rounds, slice)
                        .map_err(SassUnitViewportError::Parse);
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
