//! Verify and publish ordinary Object transitions on a private cutoff branch.

use super::super::{Branch, GlrMode, MAX_STACK_DEPTH, TreeBuilder, cold_json::Tape};
use super::{Glr, Parser, Recovery, Source, SyntaxTree, TokenCache};
use crate::{
    TreeFragment,
    parse::Work,
    tree::json_recovery::{
        OBJECT, PACK_WORK, Selection, StagedSelection, select_staged_json, staged_layout,
    },
};

pub(super) fn audit<'a>(
    tree: &mut SyntaxTree,
    end: usize,
    primary: Option<usize>,
    retain_narrow: impl FnOnce(&mut SyntaxTree, &Work) -> Option<usize>,
    markers: [Option<usize>; 2],
    work: &Work,
    trial: impl FnOnce(&Work) -> Option<Tape<'a>>,
) {
    let [primary_marker, narrow_marker] = markers;
    let Some(target) = primary_marker.or(narrow_marker) else {
        return;
    };
    optional(work, |budget| {
        let tape = trial(budget)?;
        let records = tape.audit_records();
        let layout = staged_layout(records, end, target, &[], budget)?;
        let span = |index: usize| {
            let r = records[0].get(index)?;
            (r.id == usize::from(OBJECT)).then_some(r.start..r.end)
        };
        if let Some((node, span)) = primary.zip(primary_marker.and_then(span)) {
            tree.audit_staged_closure(node, span, &layout, budget);
        }
        // Preserve the legacy proof and its layout before spending anything
        // on the narrow slot. Both slots use the same measured layout.
        if let Some(span) = narrow_marker.and_then(span)
            && let Some(node) = retain_narrow(tree, budget)
        {
            tree.audit_staged_closure(node, span, &layout, budget);
        }
        tree.attach_staged_layout(layout);
        Some(())
    });
}

impl Glr<'_, '_> {
    fn staged_entry(&self, cutoff: usize) -> Option<&Branch> {
        if self.split
            || self.recovery_distance != 0
            || self.pending.len() != 1
            || !self.advanced.is_empty()
            || !self.cursor.at_boundary
            || self.cursor.byte != cutoff
            || self.parser.context_tracker.is_some()
            || !self.parser.specializers.is_empty()
            || self
                .large_reductions
                .as_ref()
                .is_some_and(|r| r.needs_unwind())
        {
            return None;
        }
        let live = self.pending.front()?;
        let stack = &live.stack;
        let reads = self.tokens.reads.as_ref()?.get();
        if stack.pos != cutoff
            || stack.trial_frames.is_some()
            || stack.context.is_some()
            || live.delete_tail
            || live.lookahead != 0
            || live.json_opening.is_some()
            || self
                .parser
                .tables
                .state(stack.state())?
                .default_reduce
                .is_some()
            || reads.eof
            || reads.end > cutoff + 1
        {
            return None;
        }
        Some(live)
    }

    pub(super) fn try_staged_json(
        &mut self,
        cutoff: usize,
        fragment: &TreeFragment<'_>,
    ) -> Option<(SyntaxTree, usize)> {
        if !self.json_capture.as_ref()?.is_staged() {
            return None;
        }
        self.staged_entry(cutoff)?;
        let tape = self.cold_json.as_ref()?.audit_cutoff()?;
        let source = self.tokens.input_source();
        let live = &self.pending[0];
        let before = self.work.remaining();
        let tree = optional(&self.work, |budget| {
            let strict = self.mode == GlrMode::EditorStrict;
            let (last, first) =
                select_staged_json(fragment, self.parser, strict, source, cutoff, budget)?;
            verify_entry(self.parser, live, &last, budget)?;
            if let Some(first) = first {
                // The private replay must independently reach a compatible
                // state at both cuts, in addition to the native check above.
                Self::warm_pair(
                    self.parser,
                    self.mode,
                    source,
                    fragment.tree,
                    &first,
                    &last,
                    budget,
                )
            } else {
                publish(
                    self.parser,
                    self.mode,
                    source,
                    &mut self.tree,
                    live,
                    tape,
                    fragment.tree,
                    &last,
                    None,
                    budget,
                )
            }
        })?;
        Some((tree, before - self.work.remaining()))
    }

    fn warm_pair(
        parser: &Parser,
        mode: GlrMode,
        source: &Source<'_>,
        old: &SyntaxTree,
        first: &StagedSelection,
        last: &StagedSelection,
        work: &Work,
    ) -> Option<SyntaxTree> {
        // Replay only in the already capped optional Work budget. This
        // creates real repeat reductions around the first opaque record,
        // not a rewrite of sizes or parents in the live tape.
        if !work.try_spend(64 + parser.tokenizers.len()) {
            return None;
        }
        let mut trial = Glr::with_source(parser, source.borrow(), mode);
        trial.work = work.clone();
        trial.tokens.reads = Some(Default::default());
        trial.enable_cold_json();
        let result = (|| {
            let start = first.selection.span.start;
            trial.replay_to(start)?;
            verify_entry(trial.parser, trial.staged_entry(start)?, first, &trial.work)?;
            let marker = push_object(
                trial.parser,
                &mut trial.tree,
                &mut trial.pending[0],
                trial.cold_json.as_mut()?,
                first,
                0,
                &trial.work,
            )?;
            trial.cursor.byte = first.selection.span.end;
            let cutoff = last.selection.span.start;
            trial.replay_to(cutoff)?;
            verify_entry(trial.parser, trial.staged_entry(cutoff)?, last, &trial.work)?;
            publish(
                trial.parser,
                trial.mode,
                source,
                &mut trial.tree,
                &trial.pending[0],
                trial.cold_json.as_ref()?.audit_cutoff()?,
                old,
                last,
                Some((marker, &first.selection)),
                &trial.work,
            )
        })();
        let charged = work.try_spend(work.remaining() - trial.work.remaining_or_zero());
        debug_assert!(charged);
        result
    }

    fn replay_to(&mut self, cutoff: usize) -> Option<()> {
        while self.cursor.byte < cutoff {
            self.cold_json.as_ref()?.audit_cutoff()?;
            if self.round().ok()?.is_some() {
                return None;
            }
        }
        Some(())
    }
}

fn verify_entry(
    parser: &Parser,
    live: &Branch,
    staged: &StagedSelection,
    work: &Work,
) -> Option<()> {
    let p = staged.progress;
    if live.stack.state() != staged.entry
        || live.stack.frames.len() != p.entry_depth
        || p.peak_depth >= MAX_STACK_DEPTH
        || live.idle.remaining() == 0
        || p.max_steps_at_position > parser.progress_budget(p.entry_depth).remaining()
        || p.exit_idle + 1 != parser.progress_budget(p.closing_depth).remaining()
        || parser
            .strict_goto(staged.entry, OBJECT, staged.selection.span.start, work)
            .ok()?
            != Some(staged.selection.exit)
    {
        return None;
    }
    Some(())
}

fn push_object(
    parser: &Parser,
    arena: &mut TreeBuilder,
    branch: &mut Branch,
    tape: &mut Tape<'_>,
    staged: &StagedSelection,
    reuse_index: usize,
    work: &Work,
) -> Option<usize> {
    let selection = &staged.selection;
    // Reserve the recorded LR work, the pushed frame (including
    // relocation), the local root and setup before the transition.
    if !work.try_spend(selection.work + branch.stack.frames.len() + 16) {
        return None;
    }
    let marker = tape
        .reuse_object(selection.span.clone(), reuse_index, work)
        .ok()?;
    branch.stack.push(selection.exit, selection.span.start);
    // The close sees one Object root, not the interior. Only verified
    // publication can turn the reuse record into output.
    arena.leaf(&mut branch.stack.roots, OBJECT, selection.span.clone());
    let end = selection.span.end;
    branch.stack.pos = end;
    branch.stack.reduce_pos = end;
    branch.idle = parser.progress_budget(staged.progress.closing_depth);
    branch.idle.spend(end, 1).ok()?;
    Some(marker)
}

#[expect(clippy::too_many_arguments)]
fn publish(
    parser: &Parser,
    mode: GlrMode,
    source: &Source<'_>,
    tree: &mut TreeBuilder,
    live: &Branch,
    mut tape: Tape<'_>,
    old: &SyntaxTree,
    last: &StagedSelection,
    first: Option<(usize, &Selection)>,
    work: &Work,
) -> Option<SyntaxTree> {
    let mut branch = live.fork(work).ok()?;
    let end = last.selection.span.end;
    let (tape, marker) = tree.with_cutoff_trial(|arena| {
        let marker = push_object(
            parser,
            arena,
            &mut branch,
            &mut tape,
            last,
            usize::from(first.is_some()),
            work,
        )?;
        let tape = close(
            parser,
            arena,
            source,
            mode == GlrMode::EditorStrict,
            branch,
            tape,
            work,
        )?;
        Some((tape, marker))
    })?;
    let (markers, selections) = match first {
        Some((at, earlier)) => ([at, marker], [earlier, &last.selection]),
        None => ([marker, marker], [&last.selection; 2]),
    };
    let count = 1 + usize::from(first.is_some());
    let layout = staged_layout(tape.audit_records(), end, marker, &markers[..count], work)?;
    let tree = layout.publish_staged(parser, old, &selections[..count], work)?;
    #[cfg(test)]
    WARM_TAPE.with(|slot| {
        if let Some(mut rows) = slot.take() {
            for slice in tape.audit_records() {
                rows.extend(slice.iter().map(|record| {
                    [
                        record.id as isize,
                        record.start as isize,
                        record.end as isize,
                        if record.size == crate::tree::json_cold::Record::REUSE {
                            -1
                        } else {
                            (record.size * 4) as isize
                        },
                    ]
                }));
            }
            slot.set(Some(rows));
        }
    });
    Some(tree)
}

#[cfg(test)]
thread_local! {
    pub(super) static WARM_TAPE: std::cell::Cell<Option<Vec<[isize; 4]>>> = const { std::cell::Cell::new(None) };
}

pub(super) fn close<'a>(
    parser: &Parser,
    tree: &mut TreeBuilder,
    source: &Source<'_>,
    strict: bool,
    mut branch: Branch,
    tape: Tape<'a>,
    work: &Work,
) -> Option<Tape<'a>> {
    let mut tokens = TokenCache::with_source(source.borrow(), parser, !strict);
    let mut recovery = Recovery {
        parser,
        work,
        tree,
        tokens: &mut tokens,
        large_reductions: None,
    };
    let mut tape = Some(tape);
    // The stock cutoff may force one empty error into the final Array. No
    // input is scanned, no candidate can fork, and no live repair is allowed.
    if !recovery
        .force_close_at_cutoff(&mut branch, &mut tape)
        .ok()?
    {
        return None;
    }
    tape.filter(Tape::recorded_cutoff_error)
}

fn optional<T>(work: &Work, run: impl FnOnce(&Work) -> Option<T>) -> Option<T> {
    let cap = (work.remaining() / 2).min(PACK_WORK);
    let budget = Work::new(cap);
    let result = run(&budget);
    let charged = work.try_spend(cap - budget.remaining_or_zero());
    debug_assert!(charged);
    result
}
