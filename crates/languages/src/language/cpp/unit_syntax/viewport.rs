use std::sync::Arc;

use crate::{
    ConfigurationError, EditError,
    language::{
        lezer::ParseError,
        unit_language::viewport::{Publication, Revision},
    },
    utf16::{EditorState, Text, Transaction, TransactionPlan},
};

use super::super::{CppParseStep, CppUnitParseJob};
use super::{ActiveCpp, CppUnitMode, CppUnitSyntax, PUBLISH, attachment};

mod clock;
mod scheduler;
pub use clock::{CppUnitClockScheduler, CppUnitIdleClock};
pub use scheduler::{CppUnitIdleStep, CppUnitIdleWork, CppUnitScheduler};

const INIT_TARGET: usize = 3_000;

pub(super) fn initial_prefix(
    active: &ActiveCpp,
    text: &Text,
) -> Result<Option<Arc<CppUnitSyntax>>, ConfigurationError> {
    match active.mode {
        CppUnitMode::StockViewport { .. } => {
            parse_prefix(active, text, text.len().min(INIT_TARGET), INIT_TARGET + 1)
        }
        _ => Ok(None),
    }
}

pub(super) fn edit_prefix(
    active: &ActiveCpp,
    text: &Text,
    target: usize,
) -> Result<Option<Arc<CppUnitSyntax>>, ConfigurationError> {
    match active.mode {
        CppUnitMode::StockViewport { edit_rounds } => {
            parse_prefix(active, text, target, edit_rounds.get())
        }
        _ => Ok(None),
    }
}

fn parse_prefix(
    active: &ActiveCpp,
    text: &Text,
    target: usize,
    rounds: usize,
) -> Result<Option<Arc<CppUnitSyntax>>, ConfigurationError> {
    let output = active
        .language
        .parse_job_utf16(text.to_units())
        .advance_prefix(target, rounds)
        .map_err(ConfigurationError::StrictSyntax)?;
    Ok(output.map(|output| {
        Arc::new(CppUnitSyntax::from_tree(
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
pub enum CppUnitViewportError {
    Parse(ParseError),
    State(EditError),
}

/// Caller-driven work for either lossless C or C++ viewport attachment.
/// Use one worker per editor and pass the current state on each request.
#[derive(Default)]
pub struct CppUnitViewport {
    binding: Option<Binding>,
}

struct Binding {
    revision: Arc<Revision>,
    job: CppUnitParseJob,
    ready: Option<Arc<CppUnitSyntax>>,
    error: Option<ParseError>,
}

impl CppUnitViewport {
    /// Check coverage in ready or published syntax without running parser work.
    /// A token that extends past the cutoff does not increase coverage.
    pub fn available(&self, state: &EditorState, upto: usize) -> Result<bool, EditError> {
        let Some(value) = attachment(state)? else {
            return Ok(false);
        };
        let Some(revision) = &value.revision else {
            return Ok(false);
        };
        Ok(self
            .ready(revision)
            .into_iter()
            .chain(value.syntax.iter())
            .any(|syntax| syntax.covers(upto)))
    }

    fn ready(&self, revision: &Arc<Revision>) -> Option<&Arc<CppUnitSyntax>> {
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
    /// An adjacent edit can retain only live work before an unread tail.
    /// Ready trees and completed jobs do not carry across edits.
    pub fn ensure(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Arc<CppUnitSyntax>>), CppUnitViewportError> {
        self.ensure_with(state, upto, |job, _| job.advance_viewport(upto, rounds))
    }

    fn ensure_with(
        &mut self,
        state: &EditorState,
        upto: usize,
        advance: impl FnOnce(&mut CppUnitParseJob, usize) -> Result<CppParseStep, ParseError>,
    ) -> Result<(usize, Option<Arc<CppUnitSyntax>>), CppUnitViewportError> {
        let value = attachment(state).map_err(|err| CppUnitViewportError::State(err.into()))?;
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
                (live.job.is_live()
                    && live
                        .job
                        .rebind_unread_tail(state.text().to_units(), first.start))
                .then_some(live.job)
            });
            self.binding = Some(Binding {
                revision: revision.clone(),
                job: retained.unwrap_or_else(|| {
                    value
                        .active
                        .language
                        .parse_job_utf16(state.text().to_units())
                }),
                ready: None,
                error: None,
            });
        }
        let live = self.binding.as_mut().expect("bound C++ viewport");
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
            return Err(CppUnitViewportError::Parse(error));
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
            CppUnitViewportError::Parse(error)
        })?;
        let syntax = step.output.map(|out| {
            Arc::new(CppUnitSyntax::from_tree(
                value.active.language.clone(),
                state.text(),
                out.tree,
                out.parsed_to,
                out.complete,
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
            CppUnitSyntax::coverage,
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
    ) -> Result<Option<Transaction>, CppUnitViewportError> {
        if self.ensure(state, upto, rounds)?.1.is_none() {
            return Ok(None);
        }
        self.publication_plan(state)
            .and_then(|plan| plan.map(|p| p.apply(state)).transpose())
            .map_err(CppUnitViewportError::State)
    }
}
