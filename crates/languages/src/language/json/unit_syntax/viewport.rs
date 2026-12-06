use std::sync::{Arc, LazyLock};

use crate::{
    ConfigurationError, EditError,
    language::{
        json::{JsonParseStep, JsonUnitParseJob, job::StagedFragment},
        lezer::ParseError,
        unit_language::viewport::{Publication, Revision},
    },
    utf16::{EditorState, StateEffectType, StateUpdate, Text, Transaction, TransactionPlan},
};

use super::{ActiveJson, Attachment, JsonUnitMode, JsonUnitSyntax, attachment};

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
    match active.mode {
        JsonUnitMode::StockViewport { .. } => {
            parse_prefix(active, text, text.len().min(INIT_TARGET), INIT_TARGET + 1)
        }
        _ => Ok(None),
    }
}

fn parse_prefix(
    active: &ActiveJson,
    text: &Text,
    target: usize,
    rounds: usize,
) -> Result<Option<Arc<JsonUnitSyntax>>, ConfigurationError> {
    let output = active
        .language
        .parse_job_utf16(text)
        .advance_prefix(target, rounds);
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

pub(super) fn update(
    previous: &Arc<Attachment>,
    revision: &Arc<Revision>,
    update: &StateUpdate<'_>,
) -> Result<Arc<Attachment>, ConfigurationError> {
    if !update.changes().is_empty() {
        let text = update.state().text();
        let syntax = match previous.active.mode {
            JsonUnitMode::StockViewport { edit_rounds } => {
                parse_prefix(&previous.active, text, text.len(), edit_rounds.get())?
            }
            _ => None,
        };
        let fragment = match previous.active.mode {
            JsonUnitMode::StockViewport { .. } => previous
                .syntax
                .as_ref()
                .zip(syntax.as_deref())
                .and_then(|(old, edited)| StagedFragment::from_edit(old, edited, update.changes())),
            _ => None,
        };
        return Ok(Arc::new(Attachment {
            active: previous.active.clone(),
            syntax,
            revision: Some(revision.changed(update.changes())),
            fragment,
        }));
    }
    if let Some(syntax) = Publication::newest(
        &PUBLISH,
        revision,
        previous.syntax.as_ref(),
        update,
        JsonUnitSyntax::coverage,
    ) {
        Ok(Arc::new(Attachment {
            active: previous.active.clone(),
            syntax: Some(syntax.clone()),
            revision: Some(revision.clone()),
            fragment: None,
        }))
    } else {
        Ok(previous.clone())
    }
}

/// Failure to parse the current input or to publish a staged tree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JsonUnitViewportError {
    Parse(ParseError),
    State(EditError),
}

/// A caller-driven worker for lossless JSON viewport attachments.
/// Live work and ready trees stay outside editor state. Use one worker for
/// each host editor and pass that editor's current state on each request.
/// An inactive viewport has no coverage and cannot publish a staged tree.
#[derive(Default)]
pub struct JsonUnitViewport {
    binding: Option<Binding>,
}

struct Binding {
    revision: Arc<Revision>,
    job: JsonUnitParseJob,
    ready: Option<Arc<JsonUnitSyntax>>,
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
            .ready(revision)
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
                (live.error.is_none() && live.job.rebind_unread_tail(state.text(), changes))
                    .then_some(live.job)
            });
            let job = retained.unwrap_or_else(|| {
                attachment
                    .active
                    .language
                    .parse_job_utf16(state.text())
                    .with_staged_fragment(attachment.fragment.as_ref())
            });
            self.binding = Some(Binding {
                revision: revision.clone(),
                job,
                ready: None,
                error: None,
            });
        }
        let live = self.binding.as_mut().expect("bound viewport");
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
            live.ready = Some(syntax.clone());
            Ok((step.rounds, Some(syntax)))
        } else {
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
        let Some(live) = &self.binding else {
            return Ok(None);
        };
        let Some(syntax) = &live.ready else {
            return Ok(None);
        };
        let Some(attachment) = attachment(state)? else {
            return Ok(None);
        };
        Publication::plan(
            &PUBLISH,
            (&live.revision, syntax),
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
