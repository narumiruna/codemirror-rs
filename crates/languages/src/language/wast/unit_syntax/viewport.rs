use crate::language::lezer::PrefixBudget;
use codemirror_syntax::session::PhysicalFragments;
use std::sync::Arc;

use crate::{
    ConfigurationError, EditError,
    language::{
        lezer::{LrParseOutput, LrParseStep, ParseError, session::UnitPrefix},
        unit_language::viewport::{Publication, Revision},
    },
    utf16::{EditorState, Text, Transaction, TransactionPlan},
};

use super::super::WastUnitParseJob;
use super::{ActiveWast, PUBLISH, WastUnitMode, WastUnitSyntax, attachment};

mod clock;
pub use clock::{WastUnitClockScheduler, WastUnitIdleClock, WastUnitIdleStep, WastUnitIdleWork};

// The round adapter has no clock. Timed attachments use Timed::initial instead.
const ROUND_INIT_TARGET: usize = 3_000;

pub(super) fn initial_prefix(
    active: &ActiveWast,
    text: &Text,
) -> Result<Option<Arc<WastUnitSyntax>>, ConfigurationError> {
    match active.mode {
        WastUnitMode::StockViewport(PrefixBudget::Rounds(_)) => parse_prefix(
            active,
            text,
            text.len().min(ROUND_INIT_TARGET),
            ROUND_INIT_TARGET + 1,
            None,
            &PhysicalFragments::default(),
        ),
        _ => Ok(None),
    }
}

pub(super) fn edit_prefix(
    active: &ActiveWast,
    text: &Text,
    target: usize,
    previous: Option<(&Arc<UnitPrefix>, &crate::utf16::ChangeDesc)>,
    physical: &PhysicalFragments,
) -> Result<Option<Arc<WastUnitSyntax>>, ConfigurationError> {
    match active.mode {
        WastUnitMode::StockViewport(PrefixBudget::Rounds(edit_rounds)) => {
            parse_prefix(active, text, target, edit_rounds, previous, physical)
        }
        _ => Ok(None),
    }
}

fn parse_prefix(
    active: &ActiveWast,
    text: &Text,
    target: usize,
    rounds: usize,
    previous: Option<(&Arc<UnitPrefix>, &crate::utf16::ChangeDesc)>,
    physical: &PhysicalFragments,
) -> Result<Option<Arc<WastUnitSyntax>>, ConfigurationError> {
    let mut job = active.language.parse_job_utf16(text.to_units());
    let shared = use_physical(&mut job, physical);
    let retained = (!shared)
        .then(|| job.0.resume_published(previous))
        .flatten();
    let output = job
        .advance_prefix(target, rounds)
        .map_err(ConfigurationError::StrictSyntax)?;
    Ok(output.map(|out| snapshot(active, text, out, job.0.unit_prefix().or(retained))))
}

fn use_physical(job: &mut WastUnitParseJob, fragments: &PhysicalFragments) -> bool {
    let session = job.0.session();
    session.track_fragment_objects();
    session.use_physical_fragments(fragments)
}

fn snapshot(
    active: &ActiveWast,
    text: &Text,
    out: LrParseOutput,
    prefix: Option<Arc<UnitPrefix>>,
) -> Arc<WastUnitSyntax> {
    let mut syntax = WastUnitSyntax::from_tree(
        active.language.clone(),
        text,
        out.tree,
        out.parsed_to,
        out.complete,
    );
    syntax.prefix = prefix;
    Arc::new(syntax)
}

/// Failure to parse the live input or publish a ready snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WastUnitViewportError {
    Parse(ParseError),
    State(EditError),
}

/// Caller-driven work for either lossless WAST viewport attachment.
/// Use one worker per editor. Pass the current state on each request. Only
/// an adopted transaction exposes ready syntax to the state's services.
/// A parse error is returned to the caller and does not change the state.
#[derive(Default)]
pub struct WastUnitViewport {
    binding: Option<Binding>,
}

struct Binding {
    revision: Arc<Revision>,
    job: WastUnitParseJob,
    fragments: PhysicalFragments,
    ready: Option<Arc<WastUnitSyntax>>,
    restart_stage: bool,
    error: Option<ParseError>,
}

impl WastUnitViewport {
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

    fn ready(&self, revision: &Arc<Revision>) -> Option<&Arc<WastUnitSyntax>> {
        self.binding
            .as_ref()
            .filter(|binding| Arc::ptr_eq(revision, &binding.revision))
            .and_then(|binding| binding.ready.as_ref())
    }

    /// Do at most `rounds` live parser rounds without publishing. Return the
    /// rounds used and a snapshot if it covers `upto`. Targets count exact
    /// units, can fall inside a surrogate pair, and need not increase.
    /// Targets past EOF do no work. A round can scan an entire token; input
    /// setup and staging use work separate from the live rounds.
    pub fn ensure(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Arc<WastUnitSyntax>>), WastUnitViewportError> {
        if let Some(cx) = attachment(state)
            .map_err(EditError::from)?
            .and_then(|v| v.timed.clone())
        {
            return cx
                .ensure(upto, rounds)
                .map_err(WastUnitViewportError::Parse);
        }
        self.ensure_with(state, upto, |job, _| job.advance_viewport(upto, rounds))
    }

    fn ensure_with(
        &mut self,
        state: &EditorState,
        upto: usize,
        advance: impl FnOnce(&mut WastUnitParseJob, usize) -> Result<LrParseStep, ParseError>,
    ) -> Result<(usize, Option<Arc<WastUnitSyntax>>), WastUnitViewportError> {
        let value = attachment(state).map_err(|err| WastUnitViewportError::State(err.into()))?;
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
            let mut fresh = value
                .active
                .language
                .parse_job_utf16(state.text().to_units());
            let physical = use_physical(&mut fresh, &value.physical);
            let retained = self.binding.take().and_then(|mut live| {
                let changes = revision.changes_from(&live.revision)?;
                let (first, _) = changes.changed_ranges().next()?;
                (!physical
                    && live.error.is_none()
                    && live
                        .job
                        .rebind_unread_tail(state.text().to_units(), first.start))
                .then_some(live.job)
            });
            self.binding = Some(Binding {
                revision: revision.clone(),
                job: retained.unwrap_or_else(|| {
                    if !physical
                        && let Some(prefix) = value.syntax.as_ref().and_then(|s| s.prefix.as_ref())
                    {
                        fresh.0.use_unit_prefix(prefix, state.text().len());
                    }
                    fresh
                }),
                fragments: value.physical.clone(),
                ready: None,
                restart_stage: false,
                error: None,
            });
        }
        let live = self.binding.as_mut().expect("bound WAST viewport");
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
            return Err(WastUnitViewportError::Parse(error));
        }
        if std::mem::take(&mut live.restart_stage) {
            let mut job = value
                .active
                .language
                .parse_job_utf16(state.text().to_units());
            if use_physical(&mut job, &live.fragments) {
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
            // Preserve manual error handling. In stock mode, a failed stage
            // does not end live work or prevent trying a different cutoff.
            if value.active.mode == WastUnitMode::ManualViewport || !live.job.is_live() {
                live.error = Some(error);
            }
            WastUnitViewportError::Parse(error)
        })?;
        let syntax = step.output.map(|out| {
            let prefix = if matches!(value.active.mode, WastUnitMode::StockViewport(_)) {
                live.job
                    .0
                    .unit_prefix()
                    .or_else(|| live.ready.as_ref().and_then(|s| s.prefix.clone()))
                    .or_else(|| value.syntax.as_ref().and_then(|s| s.prefix.clone()))
            } else {
                None
            };
            snapshot(&value.active, state.text(), out, prefix)
        });
        if let Some(s) = &syntax {
            live.fragments = live.fragments.add_tree(s.tree.raw());
            live.restart_stage = matches!(value.active.mode, WastUnitMode::StockViewport(_));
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
                WastUnitSyntax::coverage,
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
            WastUnitSyntax::coverage,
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
    ) -> Result<Option<Transaction>, WastUnitViewportError> {
        if self.ensure(state, upto, rounds)?.1.is_none() {
            return Ok(None);
        }
        self.publication_plan(state)
            .and_then(|plan| plan.map(|p| p.apply(state)).transpose())
            .map_err(WastUnitViewportError::State)
    }
}
