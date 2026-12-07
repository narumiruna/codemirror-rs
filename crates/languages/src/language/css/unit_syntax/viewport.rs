use std::sync::Arc;

use crate::{
    ConfigurationError, EditError,
    language::{
        lezer::ParseError,
        unit_language::viewport::{Publication, Revision},
    },
    utf16::{EditorState, Text, Transaction, TransactionPlan},
};

use crate::language::lezer::{LrParseStep, LrUnitParseJob};

use super::{CssLanguage, CssUnitSyntax, PUBLISH, attachment};

mod clock;
pub use crate::language::unit_language::viewport::scheduler::{
    IdleStep as CssUnitIdleStep, IdleWork as CssUnitIdleWork,
};
pub use clock::{CssUnitClockScheduler, CssUnitIdleClock};

const INIT_TARGET: usize = 3_000;

pub(super) fn initial_prefix(
    language: &CssLanguage,
    text: &Text,
) -> Result<Option<Arc<CssUnitSyntax>>, ConfigurationError> {
    parse_prefix(
        language,
        text,
        text.len().min(INIT_TARGET),
        INIT_TARGET + 1,
        None,
    )
}

pub(super) fn parse_prefix(
    language: &CssLanguage,
    text: &Text,
    target: usize,
    rounds: usize,
    previous: Option<(
        &Arc<crate::language::lezer::session::UnitPrefix>,
        &crate::utf16::ChangeDesc,
    )>,
) -> Result<Option<Arc<CssUnitSyntax>>, ConfigurationError> {
    let mut job = language.viewport_job(text.to_units());
    let seed = job.resume_published(previous);
    let output = job
        .advance_prefix(target, rounds)
        .map_err(ConfigurationError::StrictSyntax)?;
    Ok(output.map(|output| {
        Arc::new(CssUnitSyntax::from_tree(
            language.clone(),
            text,
            output.tree,
            output.parsed_to,
            output.complete,
            job.unit_prefix().or(seed),
        ))
    }))
}

/// Failure to parse or stage syntax, or to publish a ready snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CssUnitViewportError {
    Parse(ParseError),
    State(EditError),
}

/// Caller-driven work for the opt-in lossless CSS viewport.
/// Use one worker per editor and pass the current state on each request.
#[derive(Default)]
pub struct CssUnitViewport {
    binding: Option<Binding>,
}

struct Binding {
    revision: Arc<Revision>,
    job: LrUnitParseJob,
    ready: Option<Arc<CssUnitSyntax>>,
    error: Option<ParseError>,
}

impl CssUnitViewport {
    /// Check coverage in ready or published syntax without running parser work.
    /// A token that extends past the cutoff does not increase coverage.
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
            .any(|syntax| syntax.covers(upto)))
    }

    fn ready(&self, revision: &Arc<Revision>) -> Option<&Arc<CssUnitSyntax>> {
        self.binding
            .as_ref()
            .filter(|live| Arc::ptr_eq(revision, &live.revision))
            .and_then(|live| live.ready.as_ref())
    }

    /// Run at most `rounds` live position rounds, without publishing. Return
    /// the rounds used and any snapshot that covers `upto`. Targets count
    /// exact units, need not increase, and do no work past EOF. Input setup
    /// and staging are outside the live round budget; a round can scan a
    /// whole token. A live error is kept for this revision, but does not
    /// discard ready or published coverage. A cutoff error is not kept.
    /// An adjacent edit can retain a verified live frontier, or the first
    /// eligible staged prefix of a completed job. Ready trees are not reused.
    pub fn ensure(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Arc<CssUnitSyntax>>), CssUnitViewportError> {
        if let Some(cx) = attachment(state)
            .map_err(EditError::from)?
            .as_ref()
            .and_then(|v| v.timed.as_ref())
        {
            if upto > state.text().len() {
                return Ok((0, None));
            }
            return cx.ensure(upto, rounds).map_err(CssUnitViewportError::Parse);
        }
        self.ensure_with(state, upto, |job, _| job.advance_viewport(upto, rounds))
    }

    fn ensure_with(
        &mut self,
        state: &EditorState,
        upto: usize,
        advance: impl FnOnce(&mut LrUnitParseJob, usize) -> Result<LrParseStep, ParseError>,
    ) -> Result<(usize, Option<Arc<CssUnitSyntax>>), CssUnitViewportError> {
        let value = attachment(state).map_err(|err| CssUnitViewportError::State(err.into()))?;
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
                let changes = revision.changes_from(&live.revision)?;
                let (first, _) = changes.changed_ranges().next()?;
                live.job
                    .rebind_unread_tail(state.text().to_units(), first.start)
                    .then_some(live.job)
            });
            self.binding = Some(Binding {
                revision: revision.clone(),
                job: retained.unwrap_or_else(|| {
                    value
                        .active
                        .language
                        .viewport_job(state.text().to_units())
                        .with_completed_prefix()
                }),
                ready: None,
                error: None,
            });
        }
        let live = self.binding.as_mut().expect("bound CSS viewport");
        if let Some(out) = live
            .ready
            .iter()
            .chain(value.syntax.iter())
            .filter(|out| out.covers(upto))
            .max_by_key(|out| out.coverage())
        {
            return Ok((0, Some(out.clone())));
        }
        if let Some(error) = live.error {
            return Err(CssUnitViewportError::Parse(error));
        }
        let covered = live
            .ready
            .iter()
            .chain(value.syntax.iter())
            .map(|out| out.parsed_to())
            .max()
            .unwrap_or(0);
        let step = advance(&mut live.job, covered).map_err(|error| {
            if !live.job.is_live() {
                live.error = Some(error);
            }
            CssUnitViewportError::Parse(error)
        })?;
        let syntax = step.output.map(|out| {
            Arc::new(CssUnitSyntax::from_tree(
                value.active.language.clone(),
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

    /// Plan publication of a newer ready tree for this revision. A selection
    /// update can carry the effect. Nonempty edits, parser replacement, or
    /// detachment invalidate the effect even if the resulting text is equal.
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
                CssUnitSyntax::coverage,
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
            CssUnitSyntax::coverage,
        )
    }

    /// Ensure coverage and return an update if a newer tree is ready. The
    /// caller must adopt the returned state. This runs state fields but not
    /// transaction hooks. A failed update keeps the ready tree for retry.
    pub fn force(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Transaction>, CssUnitViewportError> {
        if self.ensure(state, upto, rounds)?.1.is_none() {
            return Ok(None);
        }
        self.publication_plan(state)
            .and_then(|plan| plan.map(|p| p.apply(state)).transpose())
            .map_err(CssUnitViewportError::State)
    }
}
