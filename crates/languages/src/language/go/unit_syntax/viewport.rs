use std::sync::Arc;

use crate::{
    ConfigurationError, EditError,
    language::{
        lezer::{ParseError, PrefixBudget},
        unit_language::viewport::{Publication, Revision},
    },
    utf16::{EditorState, Text, Transaction, TransactionPlan},
};

use super::super::{GoParseStep, GoUnitParseJob};
use super::{ActiveGo, GoBodyFragments, GoUnitMode, GoUnitSyntax, PUBLISH, attachment};

mod clock;
mod scheduler;
pub use clock::{GoUnitClockScheduler, GoUnitIdleClock};
pub use scheduler::{GoUnitIdleStep, GoUnitIdleWork, GoUnitScheduler};

const INIT_TARGET: usize = 3_000;

pub(super) fn initial_prefix(
    active: &ActiveGo,
    text: &Text,
) -> Result<Option<Arc<GoUnitSyntax>>, ConfigurationError> {
    match &active.mode {
        GoUnitMode::StockViewport(budget) => parse_prefix(
            active,
            text,
            text.len().min(INIT_TARGET),
            match budget {
                PrefixBudget::Rounds(_) => &PrefixBudget::Rounds(INIT_TARGET + 1),
                timed => timed,
            },
            &GoBodyFragments::default(),
        ),
        _ => Ok(None),
    }
}

pub(super) fn edit_prefix(
    active: &ActiveGo,
    text: &Text,
    target: usize,
    seed: &GoBodyFragments,
) -> Result<Option<Arc<GoUnitSyntax>>, ConfigurationError> {
    match &active.mode {
        GoUnitMode::StockViewport(budget) => parse_prefix(active, text, target, budget, seed),
        _ => Ok(None),
    }
}

fn parse_prefix(
    active: &ActiveGo,
    text: &Text,
    target: usize,
    budget: &PrefixBudget,
    seed: &GoBodyFragments,
) -> Result<Option<Arc<GoUnitSyntax>>, ConfigurationError> {
    let mut job = active.language.parse_job_utf16(text.to_units());
    job.track_bodies(seed);
    let output = job
        .advance_budget(target, budget)
        .map_err(ConfigurationError::StrictSyntax)?;
    Ok(output.map(|output| {
        Arc::new(GoUnitSyntax::from_tree(
            active.language.clone(),
            text,
            output.tree,
            output.parsed_to,
            output.complete,
            job.body_fragments(),
        ))
    }))
}

/// Failure to parse or stage syntax, or to publish a ready snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GoUnitViewportError {
    Parse(ParseError),
    State(EditError),
}

/// Caller-driven work for either lossless Go viewport attachment.
/// Use one worker per editor. Pass the current state on each request. Only
/// an adopted transaction exposes ready syntax to the state's services.
#[derive(Default)]
pub struct GoUnitViewport {
    binding: Option<Binding>,
}

struct Binding {
    revision: Arc<Revision>,
    job: GoUnitParseJob,
    ready: Option<Arc<GoUnitSyntax>>,
    error: Option<ParseError>,
}

impl GoUnitViewport {
    /// Check coverage in published or ready syntax for this revision without
    /// running parser work. A token overrun does not increase coverage.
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

    fn ready(&self, revision: &Arc<Revision>) -> Option<&Arc<GoUnitSyntax>> {
        self.binding
            .as_ref()
            .filter(|binding| Arc::ptr_eq(revision, &binding.revision))
            .and_then(|binding| binding.ready.as_ref())
    }

    /// Do at most `rounds` live parser rounds without publishing. Return the
    /// rounds used and a snapshot if it covers `upto`. Targets count exact
    /// units, can fall inside a surrogate pair, and need not increase.
    /// Targets past EOF do no work. A round can scan an entire token; input
    /// setup and staging use work separate from the live rounds. A strict
    /// cutoff error does not stop the live parse. A live parse error is kept
    /// for this revision and does not discard ready or published coverage.
    pub fn ensure(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Arc<GoUnitSyntax>>), GoUnitViewportError> {
        if let Some(cx) = attachment(state)
            .map_err(EditError::from)?
            .as_ref()
            .and_then(|v| v.timed.as_ref())
        {
            if upto > state.text().len() {
                return Ok((0, None));
            }
            return cx.ensure(upto, rounds).map_err(GoUnitViewportError::Parse);
        }
        self.ensure_with(state, upto, |job, _| job.advance_viewport(upto, rounds))
    }

    fn ensure_with(
        &mut self,
        state: &EditorState,
        upto: usize,
        advance: impl FnOnce(&mut GoUnitParseJob, usize) -> Result<GoParseStep, ParseError>,
    ) -> Result<(usize, Option<Arc<GoUnitSyntax>>), GoUnitViewportError> {
        let value = attachment(state).map_err(|err| GoUnitViewportError::State(err.into()))?;
        let Some((value, revision)) = value.as_ref().and_then(|v| Some((v, v.revision.as_ref()?)))
        else {
            self.binding = None;
            return Ok((0, None));
        };
        if upto > state.text().len() {
            return Ok((0, None));
        }
        // The stock ParseContext closes its parse when it publishes a stopped
        // tree. Start the next target with that tree and its unconsumed tail.
        // Do not restart interrupted work that has not been published.
        if matches!(value.active.mode, GoUnitMode::StockViewport(_))
            && let (Some(ready), Some(published)) = (self.ready(revision), value.syntax.as_ref())
            && Arc::ptr_eq(ready, published)
            && !published.fragments.is_empty()
            && !published.covers(upto)
        {
            self.binding = None;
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
                (live.error.is_none()
                    && live
                        .job
                        .rebind_unread_tail(state.text().to_units(), first.start))
                .then_some(live.job)
            });
            self.binding = Some(Binding {
                revision: revision.clone(),
                job: retained.unwrap_or_else(|| {
                    let mut job = value
                        .active
                        .language
                        .parse_job_utf16(state.text().to_units());
                    job.track_bodies(value.fragments());
                    job
                }),
                ready: None,
                error: None,
            });
        }
        let live = self.binding.as_mut().expect("bound Go viewport");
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
            return Err(GoUnitViewportError::Parse(error));
        }
        let covered = live
            .ready
            .iter()
            .chain(value.syntax.iter())
            .map(|out| out.parsed_to())
            .max()
            .unwrap_or(0);
        let step = advance(&mut live.job, covered).map_err(|error| {
            // A strict cutoff can fail to close even when the live parse can
            // continue. Cache errors only after the live job ends.
            if !live.job.is_live() {
                live.error = Some(error);
            }
            GoUnitViewportError::Parse(error)
        })?;
        let syntax = step.output.map(|out| {
            Arc::new(GoUnitSyntax::from_tree(
                value.active.language.clone(),
                state.text(),
                out.tree,
                out.parsed_to,
                out.complete,
                live.job.body_fragments(),
            ))
        });
        if syntax.is_some() {
            live.ready.clone_from(&syntax);
        }
        Ok((step.rounds, syntax))
    }

    /// Plan publication of a newer ready tree for the current revision. Use
    /// this plan for a syntax-only update or include its effect in a selection
    /// update. An edit, parser replacement, or detachment invalidates it.
    pub fn publication_plan(
        &self,
        state: &EditorState,
    ) -> Result<Option<TransactionPlan>, EditError> {
        let Some(value) = attachment(state)? else {
            return Ok(None);
        };
        if let (Some(cx), Some(revision)) = (&value.timed, &value.revision) {
            return cx.plan(
                &PUBLISH,
                revision,
                value.syntax.as_ref(),
                GoUnitSyntax::coverage,
            );
        }
        let Some(live) = &self.binding else {
            return Ok(None);
        };
        let Some(syntax) = &live.ready else {
            return Ok(None);
        };
        Publication::plan(
            &PUBLISH,
            (&live.revision, syntax),
            (value.revision.as_ref(), value.syntax.as_ref()),
            state.text().len(),
            GoUnitSyntax::coverage,
        )
    }

    /// Ensure coverage and return an update if there is a new tree to publish.
    /// The caller adopts the returned state. This low-level update runs state
    /// fields, but not transaction hooks. A failed update keeps the ready tree.
    pub fn force(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Transaction>, GoUnitViewportError> {
        if self.ensure(state, upto, rounds)?.1.is_none() {
            return Ok(None);
        }
        self.publication_plan(state)
            .and_then(|plan| plan.map(|p| p.apply(state)).transpose())
            .map_err(GoUnitViewportError::State)
    }
}
