//! View-owned staged Markdown code mounts. Never dispatch a tree from another revision.
use super::{
    MarkdownUnitSyntax, markdown_syntax_utf16, unit_code::CodeWork, unit_install::prepare,
};
use crate::{
    EditError,
    language::unit_language::{
        active_markdown,
        viewport::{
            Publication,
            scheduler::{IdleStep, IdleWork, ScheduledViewport, Scheduler, Status},
        },
    },
    utf16::{ChangeSet, EditorState, StateEffectType, StateUpdate, TransactionPlan},
    view::utf16::{EditorView, PluginContext, ViewUpdate},
};
use codemirror_language::utf16::parse_worker::{IdleParser, ParseWorker};
use std::sync::{Arc, LazyLock};

static PUBLISH: LazyLock<StateEffectType<Publication<MarkdownUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);
fn key(s: &MarkdownUnitSyntax) -> (usize, bool) {
    (s.coverage, s.is_complete())
}
pub(super) fn adopt<'a>(
    old: &Arc<MarkdownUnitSyntax>,
    update: &'a StateUpdate<'_>,
) -> Option<&'a Arc<MarkdownUnitSyntax>> {
    Publication::newest(&PUBLISH, &old.revision, Some(old), update, key)
}

#[derive(Default)]
struct MountViewport {
    work: Option<(MarkdownUnitSyntax, Vec<CodeWork>)>,
    ready: Option<Arc<MarkdownUnitSyntax>>,
}
impl ScheduledViewport for MountViewport {
    type Error = EditError;
    fn status(&self, state: &EditorState) -> Result<Option<Status>, EditError> {
        Ok(markdown_syntax_utf16(state)?.map(|old| Status {
            revision: old.revision.clone(),
            published: Some(key(&old)),
            ready: self
                .ready
                .as_ref()
                .filter(|s| Arc::ptr_eq(&old.revision, &s.revision))
                .map(|s| key(s)),
        }))
    }
    fn ensure_target(
        &mut self,
        state: &EditorState,
        target: usize,
        rounds: usize,
    ) -> Result<(usize, bool), EditError> {
        let Some(old) = markdown_syntax_utf16(state)? else {
            return Ok((0, false));
        };
        if !self
            .work
            .as_ref()
            .is_some_and(|(s, _)| s.coverage == target && Arc::ptr_eq(&s.revision, &old.revision))
        {
            self.ready = None;
            let config = active_markdown(&state.context())?.expect("active Markdown");
            let unchanged = ChangeSet::of(state.text().len(), [])?;
            let mut jobs = Vec::new();
            let Some(next) = prepare(
                state.text(),
                config,
                target,
                old.revision.clone(),
                Some((&old, unchanged.desc())),
                Some(&mut jobs),
            )?
            else {
                self.work = None;
                return Ok((0, true));
            };
            jobs.reverse();
            self.work = Some((next, jobs));
        }
        let (next, jobs) = self.work.as_mut().unwrap();
        let mut used = 0;
        while let Some(job) = jobs.last_mut() {
            match job.advance(rounds - used) {
                Err(error) => {
                    job.check_error(error)?;
                    jobs.pop();
                }
                Ok(step) => {
                    used += step.rounds;
                    let Some(out) = step.output else {
                        return Ok((used, false));
                    };
                    next.mount_result(jobs.pop().unwrap(), out);
                }
            }
        }
        self.ready = Some(Arc::new(self.work.take().unwrap().0));
        Ok((used, true))
    }
    fn publication_plan(&self, state: &EditorState) -> Result<Option<TransactionPlan>, EditError> {
        let (Some(old), Some(next)) = (markdown_syntax_utf16(state)?, self.ready.as_ref()) else {
            return Ok(None);
        };
        Publication::plan(
            &PUBLISH,
            (&next.revision, next),
            (Some(&old.revision), Some(&old)),
            state.text().len(),
            key,
        )
    }
}

/// Host adapter for the stock Markdown attachment with Lezer code parsers.
pub struct MarkdownCodeWorker(Scheduler<MountViewport>);

/// A host wake belongs to the observed Markdown revision and view.
pub struct MarkdownCodeTicket(
    IdleWork,
    Arc<crate::language::unit_language::viewport::Revision>,
);
impl IdleParser for MarkdownCodeWorker {
    type Ticket = MarkdownCodeTicket;
    type Step = IdleStep;
    type Clock<'a> = ();
    type Error = EditError;
    fn from_context(ctx: PluginContext<'_>) -> Result<Option<Self>, EditError> {
        Ok(Some(Self(Scheduler::for_view(
            ctx.state,
            ctx.viewport.interval().end,
        )?)))
    }
    fn bind(view: &EditorView) -> Result<Self, EditError> {
        Ok(Self(Scheduler::new(view)?))
    }
    fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.0.update(update)
    }
    fn pending(&self) -> Option<MarkdownCodeTicket> {
        Some(MarkdownCodeTicket(
            self.0.idle_work()?,
            self.0.revision()?.clone(),
        ))
    }
    fn run(
        &mut self,
        view: &mut EditorView,
        ticket: &MarkdownCodeTicket,
        rounds: usize,
        _: (),
    ) -> Result<Option<IdleStep>, EditError> {
        if !self.0.revision().is_some_and(|r| Arc::ptr_eq(r, &ticket.1)) {
            return Ok(None);
        }
        self.0.run_idle(view, &ticket.0, rounds)
    }
}
/// Deliver host idle wakes through the parse worker installed by the attachment.
pub fn markdown_code_worker_utf16() -> &'static ParseWorker<MarkdownCodeWorker> {
    static WORKER: LazyLock<ParseWorker<MarkdownCodeWorker>> = LazyLock::new(ParseWorker::default);
    &WORKER
}
