//! Verify and publish ordinary JSON container transitions on a private cutoff branch.

use super::super::{Branch, GlrMode, MAX_STACK_DEPTH, TreeBuilder, cold_tape::Tape};
use super::{Glr, Parser, Recovery, Source, SyntaxTree, TokenCache};
use crate::{
    parse::Work,
    tree::json_recovery::{PACK_WORK, StagedSelection, select_staged_json, staged_layout},
};

impl Parser {
    /// The exact stock JSON grammar with packed unit fragment publication.
    /// Do not enable this policy on a configured grammar or a byte parser.
    #[doc(hidden)]
    pub fn stock_json_fragment_parser() -> Self {
        let mut parser = Self::stock_json();
        parser.packed_unit_output = true;
        parser.forward_unit_fragments = true;
        parser
    }
}

impl super::RecoveringSession {
    /// Use packed Tree objects from independent JSON publications. Call once
    /// on a fresh whole-input or ranged JSON job. Keep the JSON recovery
    /// policy and track lookahead on the live tape before the first scan.
    #[doc(hidden)]
    pub fn use_json_fragment_objects(
        &mut self,
        fragments: &super::PhysicalFragments,
        rows: impl Iterator<Item = usize>,
        properties: impl std::any::Any + Send + Sync,
    ) -> bool {
        if !self.track_json_objects(rows, properties) {
            return false;
        }
        let used = self.use_physical_fragments(fragments);
        self.allow_recovered_json();
        used
    }

    #[doc(hidden)]
    pub fn use_json_mounted_objects<'a>(
        &mut self,
        gaps: impl Iterator<Item = (crate::TreeFragment<'a>, [bool; 2])>,
        rows: impl Iterator<Item = usize>,
        properties: impl std::any::Any + Send + Sync,
    ) {
        if self.track_json_objects(rows, properties) {
            self.use_mounted_fragments(gaps);
            self.allow_recovered_json();
        }
    }

    fn track_json_objects(
        &mut self,
        rows: impl Iterator<Item = usize>,
        properties: impl std::any::Any + Send + Sync,
    ) -> bool {
        if !self.start_json_tape {
            return false;
        }
        let Some(parse) = self.live.as_mut() else {
            return false;
        };
        if !parse.parser.forward_unit_fragments || parse.parser.json_recovery_id.is_none() {
            return false;
        }
        let count = usize::from(parse.parser.eof);
        let keys: Box<[_]> = rows.take(count + 1).collect();
        if keys.len() != count {
            return false;
        }
        self.start_json_tape = false;
        parse.tokens.physical_node_types =
            Some(std::sync::Arc::new(crate::tree::cold::wast::PhysicalRows {
                keys,
                value: std::sync::Arc::new(properties),
            }));
        parse.enable_cold_tape(false);
        parse
            .cold_tape
            .as_mut()
            .expect("fresh JSON unit job")
            .wast_capture = true;
        parse.track_physical_history();
        true
    }

    fn allow_recovered_json(&mut self) {
        if let Some(parse) = &mut self.live
            && let Some(cursor) = &mut parse.wast_cursor
        {
            // getGoto does not inspect a verified object's descendants.
            // Strictness still applies to every live shift and reduction.
            cursor.allow_recovered = true;
            cursor.node_types = parse.tokens.physical_node_types.clone();
        }
    }
}

pub(super) fn audit<'a>(
    tree: &mut SyntaxTree,
    parser: &Parser,
    end: usize,
    projections: Vec<Option<crate::tree::json_recovery::Projection<'_>>>,
    markers: &[Option<usize>],
    work: &Work,
    trial: impl FnOnce(&Work) -> Option<Tape<'a>>,
) {
    let Some(&target) = markers.iter().flatten().next() else {
        return;
    };
    optional(work, |budget| {
        let nodes: Vec<_> = projections
            .into_iter()
            .map(|p| p.and_then(|p| p.retain(tree, parser, budget)))
            .collect();
        if nodes.iter().all(Option::is_none) {
            return None;
        }
        let tape = trial(budget)?;
        let records = tape.audit_records();
        let layout = staged_layout(records, end, target, &[], budget)?;
        for (node, marker) in nodes.iter().zip(markers) {
            if let (Some(node), Some(marker)) = (node, marker)
                && let Some(record) = records[0].get(*marker)
            {
                tree.audit_staged_closure(*node, record.start..record.end, &layout, budget);
            }
        }
        tree.attach_staged_layout(layout);
        Some(())
    });
}

impl Glr<'_, '_> {
    pub(in crate::parse::glr) fn tracks_json_objects(&self) -> bool {
        self.mode == GlrMode::JsonRecovering && self.tree.physical_lookahead.is_some()
    }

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

    #[cfg(test)]
    pub(super) fn try_staged_json(
        &mut self,
        cutoff: usize,
        fragment: &crate::TreeFragment<'_>,
    ) -> Option<(SyntaxTree, usize)> {
        self.try_json_fragments(
            cutoff,
            super::JsonFragmentSet {
                tree: fragment.tree,
                gaps: &[(fragment.old_range.clone(), fragment.new_range.clone())],
            },
        )
    }

    pub(super) fn try_json_fragments(
        &mut self,
        cutoff: usize,
        fragments: super::JsonFragmentSet<'_>,
    ) -> Option<(SyntaxTree, usize)> {
        if !self.json_capture.as_ref()?.is_staged() {
            return None;
        }
        self.staged_entry(cutoff)?;
        let tape = self.cold_tape.as_ref()?.audit_cutoff()?;
        let source = self.tokens.input_source();
        let live = &self.pending[0];
        let before = self.work.remaining();
        let tree = optional(&self.work, |budget| {
            let strict = self.mode == GlrMode::EditorStrict;
            let selections =
                select_staged_json(fragments, self.parser, strict, source, cutoff, budget)?;
            let (last, earlier) = selections.split_last()?;
            verify_entry(self.parser, live, last, budget)?;
            let old = fragments.tree;
            if earlier.is_empty() {
                publish(
                    self.parser,
                    self.mode,
                    source,
                    &mut self.tree,
                    live,
                    tape,
                    old,
                    last,
                    Vec::new(),
                    budget,
                )
            } else {
                Self::warm_sequence(self.parser, self.mode, source, old, earlier, last, budget)
            }
        })?;
        Some((tree, before - self.work.remaining()))
    }

    fn warm_sequence(
        parser: &Parser,
        mode: GlrMode,
        source: &Source<'_>,
        old: &SyntaxTree,
        earlier: &[StagedSelection],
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
            let mut markers = Vec::new();
            for first in earlier {
                let start = first.selection.span.start;
                trial.replay_to(start)?;
                verify_entry(trial.parser, trial.staged_entry(start)?, first, &trial.work)?;
                let marker = push_container(
                    trial.parser,
                    &mut trial.tree,
                    &mut trial.pending[0],
                    trial.cold_tape.as_mut()?,
                    first,
                    markers.len(),
                    &trial.work,
                )?;
                trial.cursor.byte = first.selection.span.end;
                markers.push((marker, first));
            }
            let cutoff = last.selection.span.start;
            trial.replay_to(cutoff)?;
            verify_entry(trial.parser, trial.staged_entry(cutoff)?, last, &trial.work)?;
            publish(
                trial.parser,
                trial.mode,
                source,
                &mut trial.tree,
                &trial.pending[0],
                trial.cold_tape.as_ref()?.audit_cutoff()?,
                old,
                last,
                markers,
                &trial.work,
            )
        })();
        let charged = work.try_spend(work.remaining() - trial.work.remaining_or_zero());
        debug_assert!(charged);
        result
    }

    fn replay_to(&mut self, cutoff: usize) -> Option<()> {
        while self.cursor.byte < cutoff {
            self.cold_tape.as_ref()?.audit_cutoff()?;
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
            .strict_goto(staged.entry, p.term, staged.selection.span.start, work)
            .ok()?
            != Some(staged.selection.exit)
    {
        return None;
    }
    Some(())
}

fn push_container(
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
        .reuse_container(selection.span.clone(), reuse_index, work)
        .ok()?;
    branch.stack.push(selection.exit, selection.span.start);
    // The close sees one container root, not the interior. Only verified
    // publication can turn the reuse record into output.
    arena.leaf(
        &mut branch.stack.roots,
        staged.progress.term,
        selection.span.clone(),
    );
    let end = selection.span.end;
    branch.stack.pos = end;
    branch.stack.reduce_pos = end;
    branch.idle = parser.progress_budget(staged.progress.closing_depth);
    branch.idle.spend(end, 1).ok()?;
    Some(marker)
}

#[expect(clippy::too_many_arguments)]
fn publish<'a>(
    parser: &Parser,
    mode: GlrMode,
    source: &Source<'_>,
    tree: &mut TreeBuilder,
    live: &Branch,
    mut tape: Tape<'_>,
    old: &SyntaxTree,
    last: &'a StagedSelection,
    mut earlier: Vec<(usize, &'a StagedSelection)>,
    work: &Work,
) -> Option<SyntaxTree> {
    let mut branch = live.fork(work).ok()?;
    let end = last.selection.span.end;
    let (tape, marker) = tree.with_cutoff_trial(|arena| {
        let marker = push_container(
            parser,
            arena,
            &mut branch,
            &mut tape,
            last,
            earlier.len(),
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
    earlier.push((marker, last));
    let (markers, selections): (Vec<_>, Vec<_>) = earlier
        .into_iter()
        .map(|(i, s)| ((i, s.progress.term), &s.selection))
        .unzip();
    let layout = staged_layout(tape.audit_records(), end, marker, &markers, work)?;
    let tree = layout.publish_staged(parser, old, &selections, work)?;
    #[cfg(test)]
    WARM_TAPE.with(|slot| {
        if let Some(mut rows) = slot.take() {
            for slice in tape.audit_records() {
                rows.extend(slice.iter().map(|record| {
                    [
                        record.id as isize,
                        record.start as isize,
                        record.end as isize,
                        if record.size == crate::tree::cold::Record::REUSE {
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
