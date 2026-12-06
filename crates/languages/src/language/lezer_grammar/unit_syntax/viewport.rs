use std::sync::{Arc, LazyLock};

use crate::{
    ConfigurationError, EditError,
    language::{
        lezer::ParseError,
        lezer_grammar::LezerParseStep,
        unit_language::viewport::{Publication, Revision},
    },
    utf16::{EditorState, StateEffectType, StateUpdate, Text, Transaction, TransactionPlan},
};

use super::super::LezerUnitParseJob;
use super::{ActiveLezer, Attachment, LezerUnitMode, LezerUnitSyntax, attachment};

mod clock;
mod scheduler;
pub use clock::{LezerUnitClockScheduler, LezerUnitIdleClock};
pub use scheduler::{LezerUnitIdleStep, LezerUnitIdleWork, LezerUnitScheduler};

static PUBLISH: LazyLock<StateEffectType<Publication<LezerUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

const INIT_TARGET: usize = 3_000;

pub(super) fn initial_prefix(
    active: &ActiveLezer,
    text: &Text,
) -> Result<Option<Arc<LezerUnitSyntax>>, ConfigurationError> {
    match active.mode {
        LezerUnitMode::StockViewport { .. } => {
            parse_prefix(active, text, text.len().min(INIT_TARGET), INIT_TARGET + 1)
        }
        _ => Ok(None),
    }
}

fn parse_prefix(
    active: &ActiveLezer,
    text: &Text,
    target: usize,
    rounds: usize,
) -> Result<Option<Arc<LezerUnitSyntax>>, ConfigurationError> {
    let output = active
        .language
        .parse_job_utf16(text.to_units())
        .advance_prefix(target, rounds)
        .map_err(ConfigurationError::StrictSyntax)?;
    Ok(output.map(|output| {
        Arc::new(LezerUnitSyntax::from_tree(
            active.language.clone(),
            text,
            output.tree,
            output.parsed_to,
            output.complete,
        ))
    }))
}

pub(super) fn update(
    previous: &Arc<Attachment>,
    revision: &Arc<Revision>,
    update: &StateUpdate<'_>,
) -> Result<Arc<Attachment>, ConfigurationError> {
    if !update.changes().is_empty() {
        let text = update.state().text();
        let syntax = match previous.active.mode {
            LezerUnitMode::StockViewport { edit_rounds } => {
                parse_prefix(&previous.active, text, text.len(), edit_rounds.get())?
            }
            _ => None,
        };
        return Ok(Arc::new(Attachment {
            active: previous.active.clone(),
            syntax,
            revision: Some(revision.changed(update.changes())),
        }));
    }
    if let Some(syntax) = Publication::newest(
        &PUBLISH,
        revision,
        previous.syntax.as_ref(),
        update,
        LezerUnitSyntax::coverage,
    ) {
        Ok(Arc::new(Attachment {
            active: previous.active.clone(),
            syntax: Some(syntax.clone()),
            revision: Some(revision.clone()),
        }))
    } else {
        Ok(previous.clone())
    }
}

/// Failure to parse the live input or publish a ready snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LezerUnitViewportError {
    Parse(ParseError),
    State(EditError),
}

/// Caller-driven work for lossless Lezer grammar viewport attachments.
/// Use one worker per editor. Pass the current state on each request. Only
/// an adopted transaction exposes ready syntax to the state's services.
#[derive(Default)]
pub struct LezerUnitViewport {
    binding: Option<Binding>,
}

struct Binding {
    revision: Arc<Revision>,
    job: LezerUnitParseJob,
    ready: Option<Arc<LezerUnitSyntax>>,
    error: Option<ParseError>,
}

impl LezerUnitViewport {
    /// Check coverage in published or ready syntax for this revision without
    /// running parser work. A token overrun does not increase coverage.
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
            .any(|out| out.covers(upto)))
    }

    fn ready(&self, revision: &Arc<Revision>) -> Option<&Arc<LezerUnitSyntax>> {
        self.binding
            .as_ref()
            .filter(|binding| Arc::ptr_eq(revision, &binding.revision))
            .and_then(|binding| binding.ready.as_ref())
    }

    /// Do at most `rounds` live parser rounds without publishing. Return the
    /// rounds used and a snapshot if it covers `upto`. A permissive job can
    /// keep one private prefix after completion if a previous stage could
    /// save it. Only an edit with the same observed input can reuse the prefix.
    /// Targets count exact
    /// units, can fall inside a surrogate pair, and need not increase.
    /// Targets past EOF do no work. A round can scan an entire token; input
    /// setup and staging use work separate from the live rounds.
    pub fn ensure(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Arc<LezerUnitSyntax>>), LezerUnitViewportError> {
        self.ensure_with(state, upto, |job, _| job.advance_viewport(upto, rounds))
    }

    fn ensure_with(
        &mut self,
        state: &EditorState,
        upto: usize,
        advance: impl FnOnce(&mut LezerUnitParseJob, usize) -> Result<LezerParseStep, ParseError>,
    ) -> Result<(usize, Option<Arc<LezerUnitSyntax>>), LezerUnitViewportError> {
        let value = attachment(state).map_err(|err| LezerUnitViewportError::State(err.into()))?;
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
                (live.error.is_none()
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
                        .viewport_job_utf16(state.text().to_units())
                }),
                ready: None,
                error: None,
            });
        }
        let live = self.binding.as_mut().expect("bound Lezer viewport");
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
            return Err(LezerUnitViewportError::Parse(error));
        }
        let covered = live
            .ready
            .iter()
            .chain(value.syntax.iter())
            .map(|syntax| syntax.parsed_to())
            .max()
            .unwrap_or(0);
        let step = advance(&mut live.job, covered).map_err(|error| {
            live.error = Some(error);
            LezerUnitViewportError::Parse(error)
        })?;
        let syntax = step.output.map(|out| {
            Arc::new(LezerUnitSyntax::from_tree(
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

    /// Plan publication of a newer ready tree for the current revision. Use
    /// this plan for a syntax-only update or include its effect in a selection
    /// update. An edit, parser replacement, or detachment invalidates it.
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
            LezerUnitSyntax::coverage,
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
    ) -> Result<Option<Transaction>, LezerUnitViewportError> {
        if self.ensure(state, upto, rounds)?.1.is_none() {
            return Ok(None);
        }
        self.publication_plan(state)
            .and_then(|plan| plan.map(|p| p.apply(state)).transpose())
            .map_err(LezerUnitViewportError::State)
    }
}
