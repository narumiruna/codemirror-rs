use std::sync::{Arc, LazyLock};

use crate::{
    ConfigurationError, EditError,
    language::{
        lezer::{ParseError, PrefixBudget, session::UnitPrefix},
        lezer_grammar::LezerParseStep,
        unit_language::viewport::{Publication, Revision},
    },
    utf16::{
        ChangeDesc, EditorState, StateEffectType, StateUpdate, Text, Transaction, TransactionPlan,
    },
};

use super::super::LezerUnitParseJob;
use super::{
    ActiveLezer, Attachment, LezerUnitMode, LezerUnitSyntax, PhysicalFragments, attachment,
};

mod clock;
mod scheduler;
pub use clock::{LezerUnitClockScheduler, LezerUnitIdleClock};
pub use scheduler::{LezerUnitIdleStep, LezerUnitIdleWork, LezerUnitScheduler};

static PUBLISH: LazyLock<StateEffectType<Publication<LezerUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

pub(super) fn initial_prefix(
    active: &ActiveLezer,
    text: &Text,
    view_end: usize,
) -> Result<Option<Arc<LezerUnitSyntax>>, ConfigurationError> {
    match &active.mode {
        LezerUnitMode::StockViewport(budget) => parse_prefix(
            active,
            text,
            view_end,
            match budget {
                PrefixBudget::Rounds(_) => &PrefixBudget::Rounds(super::INIT_TARGET + 1),
                timed => timed,
            },
            None,
            &PhysicalFragments::default(),
        ),
        _ => Ok(None),
    }
}

fn parse_prefix(
    active: &ActiveLezer,
    text: &Text,
    target: usize,
    budget: &PrefixBudget,
    previous: Option<(&Arc<UnitPrefix>, &ChangeDesc)>,
    fragments: &PhysicalFragments,
) -> Result<Option<Arc<LezerUnitSyntax>>, ConfigurationError> {
    let mut job = active.language.parse_job_utf16(text.to_units());
    let retained = if job.track_fragments(fragments) || matches!(budget, PrefixBudget::Timed(_)) {
        None
    } else {
        job.0.resume_published(previous)
    };
    let output = job
        .advance_prefix(target, budget)
        .map_err(ConfigurationError::StrictSyntax)?;
    Ok(output.map(|output| {
        Arc::new(LezerUnitSyntax::from_tree(
            active.language.clone(),
            text,
            output.tree,
            output.parsed_to,
            output.complete,
            job.0.unit_prefix().or(retained),
        ))
    }))
}

pub(super) fn update(
    previous: &Arc<Attachment>,
    revision: &Arc<Revision>,
    update: &StateUpdate<'_>,
) -> Result<Arc<Attachment>, ConfigurationError> {
    if let (Some(cx), LezerUnitMode::StockViewport(budget)) =
        (&previous.timed, &previous.active.mode)
    {
        return Ok(
            match cx.update(
                revision,
                previous.syntax.as_ref(),
                update,
                &PUBLISH,
                budget,
                LezerUnitSyntax::coverage,
            )? {
                Some(next) => Arc::new(Attachment {
                    active: previous.active.clone(),
                    syntax: next.syntax,
                    revision: Some(next.revision),
                    timed: Some(next.context),
                    fragments: Default::default(),
                }),
                None => previous.clone(),
            },
        );
    }
    let donors = &previous.fragments;
    let old = previous.syntax.as_ref();
    let covered = old.map_or(0, |s| s.parsed_to());
    if !update.changes().is_empty() {
        let text = update.state().text();
        let changes = update.changes();
        let mapped = donors.apply_changes(changes.gaps(), changes.length(), changes.new_length());
        let syntax = match &previous.active.mode {
            LezerUnitMode::StockViewport(budget) => {
                let target = revision.edit_target(changes, covered);
                let seed = old.and_then(|s| s.prefix.as_ref()).map(|p| (p, changes));
                parse_prefix(&previous.active, text, target, budget, seed, &mapped)?
            }
            _ => None,
        };
        return Ok(Arc::new(Attachment {
            active: previous.active.clone(),
            fragments: syntax
                .as_ref()
                .map(|s| mapped.add_tree(s.tree.raw()))
                .unwrap_or(mapped),
            syntax,
            revision: Some(revision.changed(changes)),
            timed: None,
        }));
    }
    let effect = Publication::newest(
        &PUBLISH,
        revision,
        previous.syntax.as_ref(),
        update,
        LezerUnitSyntax::coverage,
    );
    let Some(syntax) = effect.cloned() else {
        return Ok(previous.clone());
    };
    let fragments = donors.add_tree(syntax.tree.raw());
    Ok(Arc::new(Attachment {
        active: previous.active.clone(),
        syntax: Some(syntax),
        revision: Some(revision.clone()),
        fragments,
        timed: None,
    }))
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
    clocked: bool,
}

struct Binding {
    revision: Arc<Revision>,
    job: Option<LezerUnitParseJob>,
    fragments: PhysicalFragments,
    restart_stage: bool,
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
        if let Some(cx) = &value.timed {
            return Ok(cx.ready().is_some_and(|s| s.covers(upto)));
        }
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
        if let Some(cx) = attachment(state)
            .map_err(EditError::from)?
            .and_then(|v| v.timed.clone())
        {
            return cx
                .ensure(upto, rounds)
                .map_err(LezerUnitViewportError::Parse);
        }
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
                (!self.clocked
                    && value.fragments.is_empty()
                    && live.error.is_none()
                    && live.job.as_mut().is_some_and(|job| {
                        job.rebind_unread_tail(state.text().to_units(), first.start)
                    }))
                .then_some(live.job)
                .flatten()
            });
            self.binding = Some(Binding {
                revision: revision.clone(),
                job: Some(retained.unwrap_or_else(|| {
                    let mut job = value
                        .active
                        .language
                        .viewport_job_utf16(state.text().to_units());
                    if (self.clocked
                        || matches!(value.active.mode, LezerUnitMode::StockViewport(_)))
                        && !job.track_fragments(&value.fragments)
                        && !self.clocked
                        && let Some(prefix) = value.syntax.as_ref().and_then(|s| s.prefix.as_ref())
                    {
                        job.0.use_unit_prefix(prefix, state.text().len());
                    }
                    job
                })),
                fragments: value.fragments.clone(),
                restart_stage: false,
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
        if std::mem::take(&mut live.restart_stage) && (self.clocked || !live.fragments.is_empty()) {
            let mut job = value
                .active
                .language
                .viewport_job_utf16(state.text().to_units());
            if job.track_fragments(&live.fragments) || self.clocked {
                live.job = Some(job);
            }
        }
        let covered = live
            .ready
            .iter()
            .chain(value.syntax.iter())
            .map(|syntax| syntax.parsed_to())
            .max()
            .unwrap_or(0);
        let job = live.job.as_mut().expect("active Lezer worker");
        let step = advance(job, covered).map_err(|error| {
            if !job.0.is_live() {
                live.error = Some(error);
            }
            LezerUnitViewportError::Parse(error)
        })?;
        let syntax = step.output.map(|out| {
            Arc::new(LezerUnitSyntax::from_tree(
                value.active.language.clone(),
                state.text(),
                out.tree,
                out.parsed_to,
                out.complete,
                if matches!(value.active.mode, LezerUnitMode::StockViewport(_)) {
                    job.0
                        .unit_prefix()
                        .or_else(|| live.ready.as_ref().and_then(|s| s.prefix.clone()))
                        .or_else(|| value.syntax.as_ref().and_then(|s| s.prefix.clone()))
                } else {
                    None
                },
            ))
        });
        if let Some(s) = &syntax {
            if self.clocked || matches!(value.active.mode, LezerUnitMode::StockViewport(_)) {
                live.fragments = live.fragments.add_tree(s.tree.raw());
                live.restart_stage = true;
            }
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
        let Some(revision) = &value.revision else {
            return Ok(None);
        };
        if let Some(cx) = &value.timed {
            return cx.plan(
                &PUBLISH,
                revision,
                value.syntax.as_ref(),
                LezerUnitSyntax::coverage,
            );
        }
        let Some(syntax) = self.ready(revision) else {
            return Ok(None);
        };
        Publication::plan(
            &PUBLISH,
            (revision, syntax),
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
