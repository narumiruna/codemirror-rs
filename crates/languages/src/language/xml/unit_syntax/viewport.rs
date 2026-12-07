use crate::language::lezer::PrefixBudget;
use codemirror_syntax::session::PhysicalFragments;
use std::sync::Arc;

use crate::{
    ConfigurationError, EditError,
    language::{
        lezer::ParseError,
        unit_language::viewport::{Publication, Revision},
    },
    utf16::{EditorState, Text, Transaction, TransactionPlan},
};

use super::super::{XmlParseStep, XmlUnitParseJob};
use super::{ActiveXml, PUBLISH, XmlUnitMode, XmlUnitSyntax, attachment};

mod clock;
mod scheduler;
pub use clock::{XmlUnitClockScheduler, XmlUnitIdleClock};
pub use scheduler::{XmlUnitIdleStep, XmlUnitIdleWork, XmlUnitScheduler};

// The round adapter has no clock. Timed attachments use Timed::initial instead.
const ROUND_INIT_TARGET: usize = 3_000;

pub(super) fn initial_prefix(
    active: &ActiveXml,
    text: &Text,
) -> Result<Option<Arc<XmlUnitSyntax>>, ConfigurationError> {
    match active.mode {
        XmlUnitMode::StockViewport(PrefixBudget::Rounds(_)) => parse_prefix(
            active,
            text,
            text.len().min(ROUND_INIT_TARGET),
            ROUND_INIT_TARGET + 1,
            &PhysicalFragments::default(),
        ),
        _ => Ok(None),
    }
}

pub(super) fn edit_prefix(
    active: &ActiveXml,
    text: &Text,
    target: usize,
    mapped: &PhysicalFragments,
) -> Result<Option<Arc<XmlUnitSyntax>>, ConfigurationError> {
    match active.mode {
        XmlUnitMode::StockViewport(PrefixBudget::Rounds(edit_rounds)) => {
            parse_prefix(active, text, target, edit_rounds, mapped)
        }
        _ => Ok(None),
    }
}

fn parse_prefix(
    active: &ActiveXml,
    text: &Text,
    target: usize,
    rounds: usize,
    mapped: &PhysicalFragments,
) -> Result<Option<Arc<XmlUnitSyntax>>, ConfigurationError> {
    let mut job = active.language.parse_job_utf16(text.to_units());
    job.track_fragments();
    job.use_physical(mapped);
    let output = job
        .advance_prefix(target, rounds)
        .map_err(ConfigurationError::StrictSyntax)?;
    Ok(output.map(|output| {
        Arc::new(XmlUnitSyntax::from_tree(
            active.language.clone(),
            text,
            output.tree,
            output.parsed_to,
            output.complete,
        ))
    }))
}

/// Failure to parse or stage syntax, or to publish a ready snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XmlUnitViewportError {
    Parse(ParseError),
    State(EditError),
}

/// Caller-driven work for either lossless XML viewport attachment.
/// Use one worker per editor. Pass the current state on each request. Only
/// an adopted transaction exposes ready syntax to the state's services.
#[derive(Default)]
pub struct XmlUnitViewport {
    binding: Option<Binding>,
}

fn tracks_fragments(mode: &XmlUnitMode) -> bool {
    matches!(mode, XmlUnitMode::StockViewport(_))
}

struct Binding {
    revision: Arc<Revision>,
    job: XmlUnitParseJob,
    fragments: PhysicalFragments,
    ready: Option<Arc<XmlUnitSyntax>>,
    restart_stage: bool,
    error: Option<ParseError>,
}

impl XmlUnitViewport {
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

    fn ready(&self, revision: &Arc<Revision>) -> Option<&Arc<XmlUnitSyntax>> {
        self.binding
            .as_ref()
            .filter(|binding| Arc::ptr_eq(revision, &binding.revision))
            .and_then(|binding| binding.ready.as_ref())
    }

    /// Do at most `rounds` live parser rounds without publishing. Return the
    /// rounds used and a snapshot if it covers `upto`. Targets count exact
    /// units, can split a surrogate pair or CRLF, and need not increase.
    /// Targets past EOF do no work. A round can scan an entire token; input
    /// setup and staging use work separate from the live rounds. A strict
    /// cutoff error does not stop the live parse. A live parse error is kept
    /// for this revision and does not discard ready or published coverage.
    pub fn ensure(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Arc<XmlUnitSyntax>>), XmlUnitViewportError> {
        if let Some(cx) = attachment(state)
            .map_err(EditError::from)?
            .and_then(|v| v.timed.clone())
        {
            return cx.ensure(upto, rounds).map_err(XmlUnitViewportError::Parse);
        }
        self.ensure_with(state, upto, |job, _| job.advance_viewport(upto, rounds))
    }

    fn ensure_with(
        &mut self,
        state: &EditorState,
        upto: usize,
        advance: impl FnOnce(&mut XmlUnitParseJob, usize) -> Result<XmlParseStep, ParseError>,
    ) -> Result<(usize, Option<Arc<XmlUnitSyntax>>), XmlUnitViewportError> {
        let value = attachment(state).map_err(|err| XmlUnitViewportError::State(err.into()))?;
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
                (!tracks_fragments(&value.active.mode)
                    && live.error.is_none()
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
                    if tracks_fragments(&value.active.mode) {
                        job.track_fragments();
                        job.use_physical(&value.physical);
                    }
                    job
                }),
                fragments: value.physical.clone(),
                ready: None,
                restart_stage: false,
                error: None,
            });
        }
        let live = self.binding.as_mut().expect("bound XML viewport");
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
            return Err(XmlUnitViewportError::Parse(error));
        }
        if std::mem::take(&mut live.restart_stage)
            && let Some(s) = live.ready.as_ref()
            && s.tree.raw().has_fragment_objects()
        {
            let mut job = value
                .active
                .language
                .parse_job_utf16(state.text().to_units());
            job.track_fragments();
            if job.use_physical(&live.fragments) {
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
            XmlUnitViewportError::Parse(error)
        })?;
        let syntax = step.output.map(|out| {
            Arc::new(XmlUnitSyntax::from_tree(
                value.active.language.clone(),
                state.text(),
                out.tree,
                out.parsed_to,
                out.complete,
            ))
        });
        if let Some(s) = &syntax {
            live.fragments = live.fragments.add_tree(s.tree.raw());
            live.restart_stage = tracks_fragments(&value.active.mode);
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
                XmlUnitSyntax::coverage,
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
            XmlUnitSyntax::coverage,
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
    ) -> Result<Option<Transaction>, XmlUnitViewportError> {
        if self.ensure(state, upto, rounds)?.1.is_none() {
            return Ok(None);
        }
        self.publication_plan(state)
            .and_then(|plan| plan.map(|p| p.apply(state)).transpose())
            .map_err(XmlUnitViewportError::State)
    }
}
