use std::sync::Arc;

use crate::{
    ConfigurationError, EditError,
    language::{
        lezer::{ParseError, PrefixBudget},
        unit_language::viewport::{Publication, Revision},
    },
    utf16::{EditorState, Text, Transaction, TransactionPlan},
};

use super::super::{RustParseStep, RustUnitParseJob};
use super::{ActiveRust, PUBLISH, PhysicalFragments, RustUnitMode, RustUnitSyntax, attachment};

mod clock;
pub use clock::{RustUnitClockScheduler, RustUnitIdleClock, RustUnitIdleStep, RustUnitIdleWork};

const INIT_TARGET: usize = 3_000;

pub(super) fn initial_prefix(
    active: &ActiveRust,
    text: &Text,
) -> Result<Option<Arc<RustUnitSyntax>>, ConfigurationError> {
    match active.mode {
        RustUnitMode::StockViewport(PrefixBudget::Rounds(_)) => parse_prefix(
            active,
            text,
            text.len().min(INIT_TARGET),
            INIT_TARGET + 1,
            &PhysicalFragments::default(),
        ),
        _ => Ok(None),
    }
}

pub(super) fn edit_prefix(
    active: &ActiveRust,
    text: &Text,
    target: usize,
    fragments: &PhysicalFragments,
) -> Result<Option<Arc<RustUnitSyntax>>, ConfigurationError> {
    match active.mode {
        RustUnitMode::StockViewport(PrefixBudget::Rounds(rounds)) => {
            parse_prefix(active, text, target, rounds, fragments)
        }
        _ => Ok(None),
    }
}

fn parse_prefix(
    active: &ActiveRust,
    text: &Text,
    target: usize,
    rounds: usize,
    fragments: &PhysicalFragments,
) -> Result<Option<Arc<RustUnitSyntax>>, ConfigurationError> {
    let mut job = active.language.parse_job_utf16(text.to_units());
    job.track_fragments(fragments);
    let output = job
        .advance_prefix(target, rounds)
        .map_err(ConfigurationError::StrictSyntax)?;
    Ok(output.map(|out| {
        Arc::new(RustUnitSyntax::from_tree(
            active.language.clone(),
            text,
            out.tree,
            out.parsed_to,
            out.complete,
        ))
    }))
}

/// Failure to parse or stage syntax, or to publish a ready snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RustUnitViewportError {
    Parse(ParseError),
    State(EditError),
}

/// Caller-driven work for either lossless Rust viewport attachment.
/// Use one worker per editor. Pass the current state on each request. Only
/// an adopted transaction exposes ready syntax to the state's services.
#[derive(Default)]
pub struct RustUnitViewport {
    binding: Option<Binding>,
}

struct Binding {
    revision: Arc<Revision>,
    job: RustUnitParseJob,
    fragments: PhysicalFragments,
    restart_stage: bool,
    ready: Option<Arc<RustUnitSyntax>>,
    error: Option<ParseError>,
}

impl RustUnitViewport {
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

    fn ready(&self, revision: &Arc<Revision>) -> Option<&Arc<RustUnitSyntax>> {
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
    /// Across an adjacent edit, the job can keep its live frontier if it
    /// verifies that it has not read the changed tail. It never keeps the
    /// previous revision's ready tree.
    pub fn ensure(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Arc<RustUnitSyntax>>), RustUnitViewportError> {
        if let Some(cx) = attachment(state)
            .map_err(EditError::from)?
            .and_then(|v| v.timed.clone())
        {
            return cx
                .ensure(upto, rounds)
                .map_err(RustUnitViewportError::Parse);
        }
        self.ensure_with(state, upto, |job, _| job.advance_viewport(upto, rounds))
    }

    fn ensure_with(
        &mut self,
        state: &EditorState,
        upto: usize,
        advance: impl FnOnce(&mut RustUnitParseJob, usize) -> Result<RustParseStep, ParseError>,
    ) -> Result<(usize, Option<Arc<RustUnitSyntax>>), RustUnitViewportError> {
        let value = attachment(state).map_err(|err| RustUnitViewportError::State(err.into()))?;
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
                (value.fragments.is_empty()
                    && live.job.is_live()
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
                    if matches!(value.active.mode, RustUnitMode::StockViewport(_)) {
                        job.track_fragments(&value.fragments);
                    }
                    job
                }),
                fragments: value.fragments.clone(),
                restart_stage: false,
                ready: None,
                error: None,
            });
        }
        let live = self.binding.as_mut().expect("bound Rust viewport");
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
            return Err(RustUnitViewportError::Parse(error));
        }
        if std::mem::take(&mut live.restart_stage) && !live.fragments.is_empty() {
            let mut job = value
                .active
                .language
                .parse_job_utf16(state.text().to_units());
            if job.track_fragments(&live.fragments) {
                live.job = job;
            }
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
            RustUnitViewportError::Parse(error)
        })?;
        let syntax = step.output.map(|out| {
            Arc::new(RustUnitSyntax::from_tree(
                value.active.language.clone(),
                state.text(),
                out.tree,
                out.parsed_to,
                out.complete,
            ))
        });
        if let Some(s) = &syntax {
            if matches!(value.active.mode, RustUnitMode::StockViewport(_)) {
                live.fragments = live.fragments.add_tree(s.tree.raw());
                live.restart_stage = true;
            }
            live.ready.clone_from(&syntax);
        }
        Ok((step.rounds, syntax))
    }

    /// Plan publication of a newer ready tree for the current revision. Use
    /// this plan for a syntax-only update or include its effect in a selection
    /// update. Applying a nonempty change set invalidates it even if the
    /// text is equal. Parser replacement and detachment also invalidate it.
    pub fn publication_plan(
        &self,
        state: &EditorState,
    ) -> Result<Option<TransactionPlan>, EditError> {
        let Some(value) = attachment(state)? else {
            return Ok(None);
        };
        if let (Some(cx), Some(rev)) = (&value.timed, &value.revision) {
            return cx.plan(
                &PUBLISH,
                rev,
                value.syntax.as_ref(),
                RustUnitSyntax::coverage,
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
            RustUnitSyntax::coverage,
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
    ) -> Result<Option<Transaction>, RustUnitViewportError> {
        if self.ensure(state, upto, rounds)?.1.is_none() {
            return Ok(None);
        }
        self.publication_plan(state)
            .and_then(|plan| plan.map(|p| p.apply(state)).transpose())
            .map_err(RustUnitViewportError::State)
    }
}
