//! One checked reuse transition in the ordinary synchronous JSON GLR loop.

use std::ops::Range;

#[cfg(test)]
mod tests;

use super::{Branch, Glr, GlrMode, MAX_STACK_DEPTH, Recovery, Work, json_capture::Capture};
use crate::{
    ParseError, Parser, SyntaxTree,
    external::Source,
    tree::json_recovery::{MIN_GAP, MIN_LIVE_UNITS, OBJECT, Selection},
};

pub(in crate::parse) struct Revision<'a> {
    tree: &'a SyntaxTree,
    before: Source<'a>,
    gap: (Range<usize>, Range<usize>),
    prefix: usize,
    suffix: usize,
}

impl<'a> Revision<'a> {
    pub(in crate::parse) fn new(
        tree: &'a SyntaxTree,
        before: Source<'a>,
        after_len: usize,
        lengths: (usize, usize),
        mut changes: impl Iterator<Item = (Range<usize>, Range<usize>)>,
    ) -> Option<Self> {
        if !tree.has_json_recovery_candidate()
            || lengths != (before.len(), after_len)
            || after_len < MIN_LIVE_UNITS
        {
            return None;
        }
        // Check only the revision profile with one interior gap and short
        // edited edges. A separate edit close to the Object can change the
        // winner even when the Object passes cutAt.
        let (old_left, new_left) = changes.next()?;
        let (old_right, new_right) = changes.next()?;
        let suffix = before.len().checked_sub(old_right.end)?;
        if changes.next().is_some()
            || old_left.start != new_left.start
            || after_len.checked_sub(new_right.end)? != suffix
            || [
                old_left.end,
                new_left.end,
                before.len() - old_right.start,
                after_len - new_right.start,
            ]
            .into_iter()
            .any(|edge| edge >= MIN_GAP)
        {
            return None;
        }
        Some(Self {
            tree,
            before,
            gap: (old_left.end..old_right.start, new_left.end..new_right.start),
            prefix: old_left.start,
            suffix,
        })
    }

    fn select(self, parser: &Parser, after: &Source<'_>, work: &Work) -> Option<Reuse<'a>> {
        let selection =
            self.tree
                .select_json_recovery(parser, &self.before, after, self.gap, work)?;
        if selection.work == 0 || !work.try_spend(self.prefix + self.suffix) {
            return None;
        }
        // The selector checked the unchanged interior gap. Check both other
        // gaps too so a stale description cannot authorize a live transition.
        let edges_match = match (&self.before, after) {
            (Source::Bytes(a), Source::Bytes(b)) => {
                same_edges(a.as_bytes(), b.as_bytes(), self.prefix, self.suffix)
            }
            (Source::Units(a), Source::Units(b)) => same_edges(a, b, self.prefix, self.suffix),
            _ => false,
        };
        edges_match.then_some(Reuse {
            old: self.tree,
            selection,
        })
    }
}

fn same_edges<T: Eq>(before: &[T], after: &[T], prefix: usize, suffix: usize) -> bool {
    before[..prefix] == after[..prefix]
        && before[before.len() - suffix..] == after[after.len() - suffix..]
}

pub(super) struct Reuse<'a> {
    pub(super) old: &'a SyntaxTree,
    pub(super) selection: Selection,
}

impl Parser {
    pub(in crate::parse) fn run_json_revision<'a>(
        &self,
        source: Source<'a>,
        revision: Revision<'a>,
    ) -> Result<SyntaxTree, ParseError> {
        let mut parse = Glr::with_source(self, source, GlrMode::JsonRecovering);
        parse.enable_json_capture();
        if parse.json_capture.is_some() {
            parse.json_reuse = revision.select(self, parse.tokens.input_source(), &parse.work);
        }
        parse.drive()
    }
}

impl Recovery<'_, '_> {
    pub(super) fn reuse_json(
        &mut self,
        branch: &mut Branch,
        reuse: &Reuse<'_>,
        capture: &mut Capture,
    ) -> bool {
        let stack = &mut branch.stack;
        let selection = &reuse.selection;
        if capture.reused.is_some()
            || stack.pos != selection.span.start
            || stack.frames.len() >= MAX_STACK_DEPTH
            || stack.trial_frames.is_some()
            || branch.json_opening.is_some()
        {
            return false;
        }
        // The caller already charged this ordinary step's work and progress.
        // Reserve the recorded old work and all live materialization costs
        // before mutating the stack. A failed lookup must not poison Work.
        let cost = selection.work + 2 * selection.records.len() + 3;
        let entry = stack.state();
        if self.work.remaining() < cost
            || self
                .parser
                .tables
                .lookup_goto(entry, OBJECT, false, |words| {
                    self.work.try_spend(words).then_some(()).ok_or(())
                })
                != Ok(Some(selection.exit))
            || !self.work.try_spend(cost)
        {
            return false;
        }
        stack.push(selection.exit, stack.pos);
        let closure = self
            .tree
            .append_json_recovery(&mut stack.roots, reuse.old, selection, entry);
        stack.pos = selection.span.end;
        stack.reduce_pos = stack.pos;
        branch.idle = self.parser.progress_budget(stack.frames.len());
        branch.records += 1;
        capture.reused = Some(capture.closures.len());
        capture.closures.push(closure);
        true
    }
}
