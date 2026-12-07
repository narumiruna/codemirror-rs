use std::sync::{Arc, LazyLock};

use crate::{
    ConfigurationError, EditError,
    language::{
        json::{JsonParseStep, JsonUnitParseJob},
        lezer::{ParseError, PrefixBudget},
        unit_language::viewport::{Publication, Revision},
    },
    utf16::{EditorState, StateEffectType, StateUpdate, Text, Transaction, TransactionPlan},
};

use super::{ActiveJson, Attachment, JsonUnitMode, JsonUnitSyntax, PhysicalFragments, attachment};

mod clock;
mod scheduler;
pub use clock::{JsonUnitClockScheduler, JsonUnitIdleClock};
pub use scheduler::{JsonUnitIdleStep, JsonUnitIdleWork, JsonUnitScheduler};

static PUBLISH: LazyLock<StateEffectType<Publication<JsonUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

const INIT_TARGET: usize = 3_000;

pub(super) fn initial_prefix(
    active: &ActiveJson,
    text: &Text,
) -> Result<Option<Arc<JsonUnitSyntax>>, ConfigurationError> {
    match &active.mode {
        JsonUnitMode::StockViewport(PrefixBudget::Rounds(_)) => parse_prefix(
            active,
            text,
            text.len().min(INIT_TARGET),
            &PrefixBudget::Rounds(INIT_TARGET + 1),
            &PhysicalFragments::default(),
        ),
        _ => Ok(None),
    }
}

fn parse_prefix(
    active: &ActiveJson,
    text: &Text,
    target: usize,
    budget: &PrefixBudget,
    fragments: &PhysicalFragments,
) -> Result<Option<Arc<JsonUnitSyntax>>, ConfigurationError> {
    let mut job = active.language.parse_job_utf16(text);
    job.use_fragments(fragments);
    let output = job.advance_prefix(target, budget);
    match output {
        Err(error) if active.language.is_strict() => Err(ConfigurationError::StrictSyntax(error)),
        Err(_) | Ok(None) => Ok(None),
        Ok(Some(output)) => Ok(Some(Arc::new(JsonUnitSyntax::from_tree(
            active.language.clone(),
            text,
            output.tree,
            output.parsed_to,
            output.complete,
        )))),
    }
}

#[derive(Clone, Default)]
pub(super) struct Progress {
    ready: Option<Ready>,
    // changes() takes the pending tree after saving the old fragments.
    // Its frontier sets the next target, not the donor boundaries.
    frontier: usize,
}

#[derive(Clone)]
struct Ready {
    syntax: Arc<JsonUnitSyntax>,
    fragments: PhysicalFragments,
}

pub(super) fn update(
    previous: &Arc<Attachment>,
    revision: &Arc<Revision>,
    update: &StateUpdate<'_>,
) -> Result<Arc<Attachment>, ConfigurationError> {
    if let (Some(cx), JsonUnitMode::StockViewport(budget)) =
        (&previous.timed, &previous.active.mode)
    {
        let Some(next) = cx.update(
            revision,
            previous.syntax.as_ref(),
            update,
            &PUBLISH,
            budget,
            JsonUnitSyntax::coverage,
        )?
        else {
            return Ok(previous.clone());
        };
        return Ok(Arc::new(Attachment {
            active: previous.active.clone(),
            timed: Some(next.context),
            syntax: next.syntax,
            revision: Some(next.revision),
            private: Default::default(),
            fragments: PhysicalFragments::default(),
        }));
    }
    let Progress {
        ready: private,
        frontier,
    } = previous.private.lock().unwrap().clone();
    if !update.changes().is_empty() {
        let text = update.state().text();
        let changes = update.changes();
        let (donors, covered) = private.as_ref().map_or_else(
            || {
                (
                    &previous.fragments,
                    previous.syntax.as_ref().map_or(0, |s| s.parsed_to()),
                )
            },
            |r| (&r.fragments, r.syntax.parsed_to()),
        );
        let mapped = donors.apply_changes(changes.gaps(), changes.length(), changes.new_length());
        let syntax = match &previous.active.mode {
            JsonUnitMode::StockViewport(budget) => parse_prefix(
                &previous.active,
                text,
                revision.edit_target(changes, covered.max(frontier)),
                budget,
                &mapped,
            )?,
            _ => None,
        };
        let fragments = syntax
            .as_ref()
            .map(|s| mapped.add_tree(s.tree.raw()))
            .unwrap_or(mapped);
        return Ok(Arc::new(Attachment {
            active: previous.active.clone(),
            timed: None,
            syntax,
            revision: Some(revision.changed(update.changes())),
            private: Default::default(),
            fragments,
        }));
    }
    let effect = Publication::newest(
        &PUBLISH,
        revision,
        previous.syntax.as_ref(),
        update,
        JsonUnitSyntax::coverage,
    );
    let ready = if let Some(syntax) = effect {
        private
            .filter(|r| Arc::ptr_eq(&r.syntax, syntax))
            .unwrap_or_else(|| Ready {
                syntax: syntax.clone(),
                fragments: previous.fragments.add_tree(syntax.tree.raw()),
            })
    } else if let Some(mut ready) = private {
        // A selection transaction also runs LanguageState.apply. It can
        // publish previously private work; the old snapshot does not change.
        if let JsonUnitMode::StockViewport(budget) = &previous.active.mode {
            let target =
                revision.edit_target(update.changes(), ready.syntax.parsed_to().max(frontier));
            if !ready.syntax.covers(target)
                && let Some(next) = parse_prefix(
                    &previous.active,
                    update.state().text(),
                    target,
                    budget,
                    &ready.fragments,
                )?
                && next.coverage() > ready.syntax.coverage()
            {
                ready.fragments = ready.fragments.add_tree(next.tree.raw());
                ready.syntax = next;
            }
        }
        ready
    } else {
        return Ok(previous.clone());
    };
    Ok(Arc::new(Attachment {
        active: previous.active.clone(),
        timed: None,
        syntax: Some(ready.syntax),
        revision: Some(revision.clone()),
        fragments: ready.fragments,
        private: Default::default(),
    }))
}

/// Failure to parse the current input or to publish a staged tree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JsonUnitViewportError {
    Parse(ParseError),
    State(EditError),
}

/// Caller-driven work for lossless JSON viewport attachments. For a timed
/// attachment, each caller advances the same private parse context. State
/// services see only the published tree. For cold and round-budget attachments,
/// retain the worker across requests to keep its live job.
#[derive(Default)]
pub struct JsonUnitViewport {
    binding: Option<Binding>,
}

struct Binding {
    revision: Arc<Revision>,
    job: JsonUnitParseJob,
    fragments: PhysicalFragments,
    restart: bool,
    ready: Option<Arc<JsonUnitSyntax>>,
    refresh: std::sync::atomic::AtomicBool,
    error: Option<ParseError>,
}

impl JsonUnitViewport {
    /// Check reached coverage without running the parser or publishing.
    /// This includes a ready tree for the same document revision.
    pub fn available(&self, state: &EditorState, upto: usize) -> Result<bool, EditError> {
        let Some(attachment) = attachment(state)? else {
            return Ok(false);
        };
        let Some(revision) = &attachment.revision else {
            return Ok(false);
        };
        Ok(self
            .ready_for(&attachment, revision)
            .as_ref()
            .into_iter()
            .chain(attachment.syntax.iter())
            .any(|out| out.covers(upto)))
    }

    fn ready(&self, revision: &Arc<Revision>) -> Option<&Arc<JsonUnitSyntax>> {
        self.binding
            .as_ref()
            .filter(|live| Arc::ptr_eq(revision, &live.revision))
            .and_then(|live| live.ready.as_ref())
    }

    fn ready_for(
        &self,
        attachment: &Attachment,
        revision: &Arc<Revision>,
    ) -> Option<Arc<JsonUnitSyntax>> {
        if let Some(cx) = &attachment.timed {
            return cx.ready();
        }
        let private = attachment.private.lock().unwrap();
        self.ready(revision)
            .into_iter()
            .chain(private.ready.as_ref().map(|r| &r.syntax))
            .max_by_key(|s| s.coverage())
            .cloned()
    }

    /// Do at most `rounds` live parser rounds without publishing. Return the
    /// rounds used and a tree if it covers `upto`. Targets count UTF-16 units,
    /// can include surrogate interiors, and need not increase. Targets past
    /// EOF do no work. A single round can scan an entire token. Allocation
    /// and staged tree construction are separate from the round quota.
    pub fn ensure(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<(usize, Option<Arc<JsonUnitSyntax>>), JsonUnitViewportError> {
        if let Some(cx) = attachment(state)
            .map_err(EditError::from)?
            .and_then(|a| a.timed.clone())
        {
            return cx
                .ensure(upto, rounds)
                .map_err(JsonUnitViewportError::Parse);
        }
        self.ensure_slice(state, upto, rounds, false)
    }

    fn ensure_slice(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
        budget_exhausted: bool,
    ) -> Result<(usize, Option<Arc<JsonUnitSyntax>>), JsonUnitViewportError> {
        self.ensure_with(state, upto, |job, covered| {
            if budget_exhausted {
                job.advance_exhausted_viewport(upto, rounds, covered)
            } else {
                job.advance_viewport(upto, rounds)
            }
        })
    }

    fn ensure_with(
        &mut self,
        state: &EditorState,
        upto: usize,
        advance: impl FnOnce(&mut JsonUnitParseJob, usize) -> Result<JsonParseStep, ParseError>,
    ) -> Result<(usize, Option<Arc<JsonUnitSyntax>>), JsonUnitViewportError> {
        let attachment =
            attachment(state).map_err(|err| JsonUnitViewportError::State(err.into()))?;
        let Some((attachment, revision)) = attachment
            .as_ref()
            .and_then(|value| value.revision.as_ref().map(|revision| (value, revision)))
        else {
            self.binding = None;
            return Ok((0, None));
        };
        if upto > state.text().len() {
            return Ok((0, None));
        }
        let private = attachment.private.lock().unwrap().ready.clone();
        if let Some(ready) = &private
            && ready.syntax.covers(upto)
        {
            return Ok((0, Some(ready.syntax.clone())));
        }
        if self
            .binding
            .as_ref()
            .is_none_or(|live| !Arc::ptr_eq(&live.revision, revision))
        {
            if let Some(output) = attachment.syntax.as_ref().filter(|out| out.covers(upto)) {
                return Ok((0, Some(output.clone())));
            }
            let retained = self.binding.take().and_then(|mut live| {
                let changes = revision.changes_from(&live.revision)?;
                (attachment.fragments.is_empty()
                    && live.error.is_none()
                    && live.job.rebind_unread_tail(state.text(), changes))
                .then_some(live.job)
            });
            let job = retained.unwrap_or_else(|| {
                let mut job = attachment.active.language.parse_job_utf16(state.text());
                if attachment.active.mode.stock() {
                    job.use_fragments(&attachment.fragments);
                }
                job
            });
            self.binding = Some(Binding {
                revision: revision.clone(),
                job,
                fragments: attachment.fragments.clone(),
                restart: false,
                refresh: Default::default(),
                ready: None,
                error: None,
            });
        }
        let live = self.binding.as_mut().expect("bound viewport");
        if let Some(ready) = private
            && live
                .ready
                .as_ref()
                .is_none_or(|s| s.coverage() < ready.syntax.coverage())
        {
            live.ready = Some(ready.syntax);
            live.fragments = ready.fragments;
            live.restart = true;
        }
        let covered = live
            .ready
            .iter()
            .chain(attachment.syntax.iter())
            .filter(|syntax| syntax.covers(upto))
            .max_by_key(|syntax| syntax.coverage());
        if let Some(syntax) = covered {
            return Ok((0, Some(syntax.clone())));
        }
        if let Some(error) = live.error {
            return Err(JsonUnitViewportError::Parse(error));
        }
        let covered = live
            .ready
            .iter()
            .chain(attachment.syntax.iter())
            .map(|syntax| syntax.parsed_to())
            .max()
            .unwrap_or(0);
        if std::mem::take(&mut live.restart) {
            let mut job = attachment.active.language.parse_job_utf16(state.text());
            // A completed stopAt or takeTree starts the next ParseContext
            // job from its fragments, even when no donor can be shifted.
            job.use_fragments(&live.fragments);
            live.job = job;
        }
        let step = advance(&mut live.job, covered).map_err(|error| {
            live.error = Some(error);
            JsonUnitViewportError::Parse(error)
        })?;
        if let Some(output) = step.output {
            let syntax = Arc::new(JsonUnitSyntax::from_tree(
                attachment.active.language.clone(),
                state.text(),
                output.tree,
                output.parsed_to,
                output.complete,
            ));
            if attachment.active.mode.stock() {
                live.fragments = live.fragments.add_tree(syntax.tree.raw());
                live.restart = !output.complete;
                let mut private = attachment.private.lock().unwrap();
                if private
                    .ready
                    .as_ref()
                    .is_none_or(|r| r.syntax.coverage() <= syntax.coverage())
                {
                    private.ready = Some(Ready {
                        syntax: syntax.clone(),
                        fragments: live.fragments.clone(),
                    });
                }
            }
            live.ready = Some(syntax.clone());
            Ok((step.rounds, Some(syntax)))
        } else {
            if step.rounds != 0
                && attachment.active.mode.stock()
                && let Some(pos) = live.job.position()
            {
                let mut private = attachment.private.lock().unwrap();
                private.frontier = private.frontier.max(pos);
            }
            Ok((step.rounds, None))
        }
    }

    /// Plan publication of the latest ready tree, if it belongs to this
    /// state and extends its coverage. The effect can accompany a selection
    /// update. It is ignored after a text edit or parser replacement, even
    /// if the new input has the same length or equal text.
    pub fn publication_plan(
        &self,
        state: &EditorState,
    ) -> Result<Option<TransactionPlan>, EditError> {
        let Some(attachment) = attachment(state)? else {
            return Ok(None);
        };
        let Some(revision) = attachment.revision.as_ref() else {
            return Ok(None);
        };
        if let Some(cx) = &attachment.timed {
            return cx.plan(
                &PUBLISH,
                revision,
                attachment.syntax.as_ref(),
                JsonUnitSyntax::coverage,
            );
        }
        let Some(syntax) = self.ready_for(&attachment, revision) else {
            return Ok(None);
        };
        Publication::plan(
            &PUBLISH,
            (revision, &syntax),
            (attachment.revision.as_ref(), attachment.syntax.as_ref()),
            state.text().len(),
            JsonUnitSyntax::coverage,
        )
    }

    /// Ensure coverage and return a transaction that publishes its ready
    /// tree, if any. No transaction is necessary when coverage is already
    /// published. Like a low-level state update, the publication runs fields
    /// but not transaction hooks. After a failed commit the ready tree can be
    /// retried with zero live rounds. The caller adopts the returned state.
    pub fn force(
        &mut self,
        state: &EditorState,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<Transaction>, JsonUnitViewportError> {
        if self.ensure(state, upto, rounds)?.1.is_none() {
            return Ok(None);
        }
        let plan = self
            .publication_plan(state)
            .map_err(JsonUnitViewportError::State)?;
        plan.map(|plan| plan.apply(state))
            .transpose()
            .map_err(JsonUnitViewportError::State)
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use crate::{
        ConfigurationError,
        language_data::json_language,
        utf16::{ChangeSpec, EditorSelection, Extension, StateContext, StateField, TextInput},
    };

    use super::{super::SYNTAX, *};

    #[test]
    fn earlier_field_can_read_the_current_prefix_during_create_and_update() {
        fn read(state: &StateContext<'_>) -> Result<Vec<u16>, ConfigurationError> {
            let value = state.field(&SYNTAX)?.unwrap();
            let syntax = value.as_ref().as_ref().unwrap().syntax.as_ref().unwrap();
            assert!(syntax.complete());
            assert_eq!(syntax.tree().root().range().end, state.text().len());
            assert_eq!(syntax.text(), state.text());
            Ok(syntax.text().to_units())
        }
        let reader = StateField::new(read, |_, update| {
            assert!(update.transaction().effects.is_empty());
            read(update.state())
        });
        let source = [91, 34, 0xd800, 0xd83d, 0xde00, 34, 93];
        let state = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(0, 0),
            Extension::group([
                (&reader).into(),
                json_language().stock_viewport_extension_utf16(NonZeroUsize::new(16).unwrap()),
            ]),
        )
        .unwrap();
        let edit = state
            .update_specs(
                &[ChangeSpec {
                    range: 2..3,
                    insert: TextInput::Units(&[0xdc00]),
                }],
                None,
            )
            .unwrap();
        assert_eq!(state.field(&reader).unwrap().unwrap().as_slice(), source);
        assert_eq!(
            edit.state.field(&reader).unwrap().unwrap().as_slice(),
            [91, 34, 0xdc00, 0xd83d, 0xde00, 34, 93]
        );
    }
}
