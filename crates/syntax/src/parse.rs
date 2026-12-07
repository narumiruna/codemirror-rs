use std::cell::Cell;

use super::{
    Action, ActionKind, ParseError, Parser, State, SyntaxTree, Tokenizer,
    context::{Context, ContextUpdate},
    tokenize::{ActionLimit, Candidate, ReadExtent, TokenCache},
    tree::{Roots, TreeBuilder},
};

mod frames;
mod glr;
pub(super) mod incremental;

use incremental::{LrReuse, Step};

pub use glr::{session, sql};
pub use incremental::{ReuseStats, TreeFragment};

#[derive(Clone, Debug)]
pub(super) struct Work(Cell<Option<usize>>);

impl Work {
    fn new(units: usize) -> Self {
        Self(Cell::new(Some(units)))
    }

    #[cfg(test)]
    pub(crate) fn for_test(units: usize) -> Self {
        Self::new(units)
    }

    pub(super) fn remaining(&self) -> usize {
        self.0.get().expect("parse stops when work is exhausted")
    }

    // An optional trial pays its cap if an operation exhausted it.
    pub(super) fn remaining_or_zero(&self) -> usize {
        self.0.get().unwrap_or_default()
    }

    // Optional output metadata must not exhaust or poison the parse budget.
    pub(super) fn try_spend(&self, units: usize) -> bool {
        if let Some(left) = self.0.get().and_then(|left| left.checked_sub(units)) {
            self.0.set(Some(left));
            true
        } else {
            false
        }
    }

    // Charge the write, and prepay any relocation and allocation/free.
    pub(super) fn push<T>(
        &self,
        offset: usize,
        items: &mut Vec<T>,
        item: T,
    ) -> Result<(), ParseError> {
        self.spend(offset, 1)?;
        if items.len() == items.capacity() {
            self.spend(offset, items.len() + 2)?;
            items.reserve_exact(items.len().max(4));
        }
        items.push(item);
        Ok(())
    }

    pub(super) fn spend(&self, offset: usize, units: usize) -> Result<(), ParseError> {
        let remaining = self.0.get().and_then(|left| left.checked_sub(units));
        self.0.set(remaining);
        remaining
            .map(|_| ())
            .ok_or(ParseError::LimitExceeded { offset })
    }
}

const LR_WORK_PER_BYTE: usize = 128;
const REDUCTION_GOTO_SLOTS: usize = 32;

#[derive(Clone, Copy)]
struct ReductionGoto {
    source: u16,
    term: u16,
    target: u16,
}

#[derive(Clone)]
pub(super) struct ReductionGotos(Box<[Option<ReductionGoto>]>);

impl ReductionGotos {
    pub(super) fn new(wide: bool) -> Self {
        // Go forks and Java recovery trials revisit more distinct (state, term)
        // pairs than the small cache holds. Misses still pay for the table walk.
        let slots = if wide { 128 } else { REDUCTION_GOTO_SLOTS };
        Self(vec![None; slots].into_boxed_slice())
    }
}

#[derive(Clone, Copy)]
struct Frame {
    state: u16,
    // Hash of LR states strictly below this frame. Replacing the state at
    // the base of a reduction does not invalidate the surviving prefix.
    // A collision still requires exact branch comparison.
    prefix_hash: u32,
    start: usize,
    output_base: Roots,
}

#[derive(Clone)]
struct Stack {
    // One-based index in the parse-local GLR tape. Zero is the ordinary prefix.
    tape_head: usize,
    marker_tail: crate::tree::marker_tail::MarkerTail,
    frames: frames::Frames,
    trial_frames: Option<TrialFrames>,
    roots: Roots,
    pos: usize,
    // Skipped tokens move `pos` but must not extend the next ordinary reduction.
    reduce_pos: usize,
    context: Option<Context>,
}

// Until an in-place force trial ends, the original prefix below `start` is
// untouched. The journal holds the original suffix in reverse order.
#[derive(Clone)]
struct TrialFrames {
    start: usize,
    saved: Vec<Frame>,
}

/// A read-only view of the active parse stack.
pub struct StackView<'a> {
    pub(super) parser: &'a Parser,
    stack: &'a Stack,
    pub(super) work: &'a Work,
}

impl StackView<'_> {
    /// The active LR state ID.
    pub fn state(&self) -> u16 {
        self.stack.state()
    }

    /// The current input position in bytes. Context hooks see the position
    /// after the action; their input cursor starts at the token or rule start.
    pub fn byte_offset(&self) -> usize {
        self.stack.pos
    }

    /// The current branch's context, if a tracker of this type is set.
    pub fn context<C: 'static>(&self) -> Option<&C> {
        self.context_value()?.get()
    }

    pub(super) fn context_value(&self) -> Option<&Context> {
        self.stack.context.as_ref()
    }

    /// Check the first action for `term`, simulating default and lookahead
    /// reductions without changing the real stack. Like Lezer's probe,
    /// this treats any non-reduction action as a match. Gotos must be exact.
    pub fn can_shift(&self, term: u16) -> Result<bool, ParseError> {
        let pos = self.stack.pos;
        let tables = &self.parser.tables;
        let mut prefix = self.stack.frames.len();
        let mut extra = Vec::new();
        if term > self.parser.max_term {
            return Ok(false);
        }
        loop {
            self.work.spend(pos, 1)?;
            let current = extra
                .last()
                .copied()
                .unwrap_or_else(|| self.stack.frames[prefix - 1].state);
            let state = tables.state(current).expect("validated state");
            let action = if let Some(action) = state.default_reduce {
                Some(action)
            } else {
                self.parser
                    .probe_action(current, state, term, pos, self.work)?
            };
            let Some(action) = action else {
                return Ok(false);
            };
            let ActionKind::Reduce {
                term, depth, stay, ..
            } = action.kind()
            else {
                return Ok(true);
            };
            let Some((base, from)) = reduction_base(prefix + extra.len(), depth, stay) else {
                return Ok(false);
            };
            let source = if from < prefix {
                self.stack.frames[from].state
            } else {
                extra[from - prefix]
            };
            let target = if stay {
                source
            } else if let Some(target) = self.parser.strict_goto(source, term, pos, self.work)? {
                target
            } else {
                return Ok(false);
            };
            extra.truncate(base.saturating_sub(prefix));
            prefix = prefix.min(base);
            extra.push(target);
        }
    }
}

fn reduction_base(len: usize, depth: u16, stay: bool) -> Option<(usize, usize)> {
    // A stay reduction removes the entry into the skip rule and restores the
    // state that was current before that entry.
    let base = len.checked_sub(usize::from(depth) + if stay { 2 } else { 0 })?;
    let source = if stay { base } else { base.checked_sub(1)? };
    Some((base, source))
}

impl Parser {
    /// Parse the complete input. Uses strict gotos and returns an error rather
    /// than splitting the stack, recovering, or returning a partial tree.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        if self.buffer_length() != crate::tree::cold::BUFFER {
            return self.parse_packed_deterministic(source);
        }
        let work = self.work_budget(source, LR_WORK_PER_BYTE);
        let mut tree = TreeBuilder::default();
        let tokens = TokenCache::new(source, self, false);
        let (roots, end) = self.run_lr::<false>(tokens, Stack::new(self), &mut tree, work, None)?;
        Ok(tree.finish(self, roots, end, None))
    }

    fn run_lr<const CHECK_EDITOR_DEPTH: bool>(
        &self,
        mut tokens: TokenCache<'_>,
        mut stack: Stack,
        tree: &mut TreeBuilder,
        work: Work,
        mut reuse: Option<LrReuse<'_, '_>>,
    ) -> Result<(Roots, usize), ParseError> {
        let mut idle = self.progress_budget(stack.frames.len());
        let mut steps_at_position = 0;
        let mut tape = reuse
            .as_ref()
            .filter(|r| r.packed.is_some())
            .map(|r| glr::OrdinaryTape::new(r.sql_layout, &work));
        if let Some(reuse) = &reuse {
            tokens.reads = Some(Cell::new(reuse.history.last_reads()));
        }
        let mut actions = Vec::new();
        loop {
            let start = stack.pos;
            let depth = stack.frames.len();
            let prior_reads =
                if let Some(structural) = reuse.as_mut().and_then(|r| r.structural.as_mut()) {
                    let reads = tokens.reads.as_ref().expect("incremental reads");
                    let fresh = steps_at_position == 0;
                    if fresh
                        && let Some(closing_depth) =
                            structural.graft(&mut stack, tree, reads, &work, None)?
                    {
                        structural.record_packed_graft(&mut tape, &work)?;
                        // The proof ends one default reduction after the last
                        // consuming shift. Restore its exact progress budget.
                        idle = self.progress_budget(closing_depth);
                        idle.spend(stack.pos, 1)?;
                        steps_at_position = 1;
                        continue;
                    }
                    structural.begin_step(tokens.input_source(), &stack, tree, &work, fresh, reads)
                } else {
                    None
                };
            work.spend(start, 1)?;
            idle.spend(start, 1)?;
            steps_at_position += 1;
            let state = self.tables.state(stack.state()).expect("validated state");
            let at_depth_limit = CHECK_EDITOR_DEPTH && depth >= glr::MAX_STACK_DEPTH;
            let mut token_term = None;
            let action = if let Some(action) = state.default_reduce {
                if at_depth_limit {
                    stack.check_depth(action)?;
                }
                if let Some(tape) = &mut tape {
                    tape.action(
                        &stack,
                        state,
                        (
                            action,
                            crate::tokenize::Token {
                                term: self.eof,
                                end: start,
                            },
                        ),
                        self,
                        &tokens,
                        &work,
                    )?;
                }
                stack.reduce(self, state, action, &work, tree, &mut tokens)?;
                action
            } else {
                // Default reductions can put the stack below the cut without
                // recovery. Otherwise let GLR handle the cut before token scan.
                if at_depth_limit && depth > glr::MAX_STACK_DEPTH {
                    return Err(ParseError::LimitExceeded { offset: start });
                }
                let view = stack.view(self, &work);
                let scan = if let Some(suffix) = reuse.as_mut().and_then(|r| r.suffix.as_mut()) {
                    suffix.actions(&mut tokens, &view, state, &mut actions)?
                } else {
                    tokens.actions(&view, state, ActionLimit::Deterministic, &mut actions)?
                };
                if let Some(tape) = &mut tape
                    && scan.lookahead != 0
                {
                    tape.observe(scan.lookahead, start, &work)?;
                }
                if let Some(&candidate) = actions.first() {
                    if at_depth_limit {
                        stack.check_action_depth(self, candidate, &work)?;
                    }
                    if steps_at_position == 1
                        && let Some(structural) = reuse.as_mut().and_then(|r| r.structural.as_mut())
                        && let Some(depth) = structural.graft(
                            &mut stack,
                            tree,
                            tokens.reads.as_ref().unwrap(),
                            &work,
                            Some((self, candidate)),
                        )?
                    {
                        structural.record_packed_graft(&mut tape, &work)?;
                        if let Some(prior) = prior_reads {
                            ReadExtent::observe(tokens.reads.as_ref(), prior.end, prior.eof);
                        }
                        idle = self.progress_budget(depth);
                        idle.spend(stack.pos, 1)?;
                        continue;
                    }
                    if let Some(tape) = &mut tape {
                        tape.action(&stack, state, candidate, self, &tokens, &work)?;
                    }
                    token_term = Some(candidate.1.term);
                    stack.apply(self, state, candidate, &work, tree, &mut tokens)?;
                    candidate.0
                } else if start == tokens.input_source().len() && state.is_accepting() {
                    if let Some(reuse) = reuse {
                        if let Some(suffix) = reuse.suffix {
                            suffix.finish(reuse.history);
                        }
                        if let Some(structural) = reuse.structural {
                            structural.finish(tree, reuse.history);
                        }
                        if let (Some(tape), Some(output)) = (tape, reuse.packed) {
                            *output =
                                tape.finish(self, start, &tokens, tree, &work, reuse.sql_layout)?;
                            if let Some(packed) = output {
                                reuse.history.map_packed_proofs(packed, &work);
                            }
                        }
                    }
                    return Ok((stack.roots, start));
                } else {
                    return Err(stack.unexpected_token(scan.main.map(|token| token.term)));
                }
            };
            if let Some(structural) = reuse.as_mut().and_then(|r| r.structural.as_mut()) {
                structural.check_lezer_reduction(&stack, action.kind(), self)?;
            }
            if let Some(prior_reads) = prior_reads {
                let structural = reuse.as_mut().unwrap().structural.as_mut().unwrap();
                structural.finish_step(
                    Step {
                        start,
                        depth,
                        steps_at_position,
                        action: action.kind(),
                        token_term,
                        default_reduce: state.default_reduce.is_some(),
                    },
                    &stack,
                    tree,
                    &work,
                    tokens.reads.as_ref().unwrap(),
                    prior_reads,
                );
            }
            if stack.pos > start {
                idle = self.progress_budget(stack.frames.len());
                steps_at_position = 0;
                if let (Some(reuse), Some(reads)) = (&mut reuse, &tokens.reads)
                    && reuse.structural.as_ref().is_none_or(|s| s.may_checkpoint())
                {
                    reuse.history.record(&stack, tree, reads.get(), &work);
                }
            }
        }
    }

    fn work_budget(&self, source: &str, per_byte: usize) -> Work {
        self.work_budget_for_len(source.len(), per_byte)
    }

    fn work_budget_for_len(&self, len: usize, per_position: usize) -> Work {
        // Long lookahead can be revisited at each position, even in a DFA.
        let local_words = self
            .tokenizers
            .iter()
            .map(|tokenizer| match tokenizer {
                Tokenizer::Local(group) => group.data.len(),
                _ => 0,
            })
            .sum::<usize>();
        let fixed = 1024
            + self.tables.states.len()
            + self.tables.state_data.len()
            + self.tables.goto.len()
            + self.tables.token_data.len()
            + local_words
            + self.specializers.len();
        Work::new(fixed.saturating_add(len.saturating_mul(per_position)))
    }

    fn progress_budget(&self, depth: usize) -> Work {
        Work::new(256 + (self.tables.state_count() + depth).saturating_mul(8))
    }

    fn probe_action(
        &self,
        id: u16,
        state: State,
        term: u16,
        pos: usize,
        work: &Work,
    ) -> Result<Option<Action>, ParseError> {
        if let Some(index) = &self.transitions {
            use crate::grammar::compact::Actions;
            work.spend(pos, 1)?;
            return Ok(match index.actions(id, term) {
                Actions::Missing => None,
                Actions::Single(first) | Actions::Split(first) => {
                    (first.raw() != 0).then_some(first)
                }
            });
        }
        self.tables.probe_action(state, term, || work.spend(pos, 1))
    }

    fn strict_goto(
        &self,
        source: u16,
        term: u16,
        pos: usize,
        work: &Work,
    ) -> Result<Option<u16>, ParseError> {
        if let Some(index) = &self.transitions {
            work.spend(pos, 1)?;
            return Ok(index.goto(source, term));
        }
        self.tables
            .lookup_goto(source, term, false, |words| work.spend(pos, words))
    }

    fn reduction_goto(
        &self,
        source: u16,
        term: u16,
        pos: usize,
        work: &Work,
        tokens: &mut TokenCache<'_>,
    ) -> Result<Option<u16>, ParseError> {
        if self.transitions.is_some() {
            return self.strict_goto(source, term, pos, work);
        }
        let Some(cache) = tokens.reduction_gotos.as_mut() else {
            return self.strict_goto(source, term, pos, work);
        };
        // Strict reductions reuse the same packed transitions across forks.
        // Charge the probe, and still meter the full table walk on a miss.
        work.spend(pos, 1)?;
        let index = ((usize::from(source) * 31) ^ usize::from(term)) & (cache.0.len() - 1);
        let slot = &mut cache.0[index];
        if let Some(entry) = slot
            && entry.source == source
            && entry.term == term
        {
            return Ok(Some(entry.target));
        }
        let target = self.strict_goto(source, term, pos, work)?;
        if let Some(target) = target {
            *slot = Some(ReductionGoto {
                source,
                term,
                target,
            });
        }
        Ok(target)
    }
}

impl Stack {
    fn new(parser: &Parser) -> Self {
        Self {
            tape_head: 0,
            marker_tail: Default::default(),
            frames: frames::Frames::new(Frame {
                state: parser.top_rule[0],
                prefix_hash: 0,
                start: 0,
                output_base: Roots::default(),
            }),
            trial_frames: None,
            roots: Roots::default(),
            pos: 0,
            reduce_pos: 0,
            context: parser.context_tracker.as_ref().map(|t| t.start.clone()),
        }
    }

    fn view<'a>(&'a self, parser: &'a Parser, work: &'a Work) -> StackView<'a> {
        StackView {
            parser,
            stack: self,
            work,
        }
    }

    fn unexpected_token(&self, term: Option<u16>) -> ParseError {
        ParseError::UnexpectedToken {
            offset: self.pos,
            state: self.state(),
            term,
        }
    }

    fn state(&self) -> u16 {
        self.frames.last().expect("stack has a start state").state
    }

    fn push_action(&mut self, state: u16, start: usize, work: &Work) -> Result<(), ParseError> {
        let frame = self.pushed_frame(state, start);
        self.frames.prepare_push(work, self.pos)?;
        self.frames.push(frame);
        Ok(())
    }

    fn push(&mut self, state: u16, start: usize) {
        self.frames.push(self.pushed_frame(state, start));
    }

    fn pushed_frame(&self, state: u16, start: usize) -> Frame {
        let top = self.frames.last().expect("start frame");
        Frame {
            state,
            prefix_hash: top.prefix_hash.wrapping_mul(16777619) ^ u32::from(top.state),
            start,
            output_base: self.roots,
        }
    }

    fn apply(
        &mut self,
        parser: &Parser,
        state: State,
        (action, token): Candidate,
        work: &Work,
        tree: &mut TreeBuilder,
        tokens: &mut TokenCache<'_>,
    ) -> Result<(), ParseError> {
        let start = tokens.lexical_start(self.pos);
        match action.kind() {
            ActionKind::Reduce { .. } => {
                let before = parser
                    .context_tracker
                    .as_ref()
                    .and_then(|tracker| tracker.reduce.as_ref())
                    .and_then(|_| self.indent_hash(parser, tree));
                self.reduce(parser, state, action, work, tree, tokens)?;
                return self.store_context_change(before, parser, tree, work);
            }
            ActionKind::Goto(target) => {
                return self.push_action(target, self.pos, work);
            }
            ActionKind::Shift(target) => {
                let skipped = parser
                    .tables
                    .state(target)
                    .expect("validated shift target")
                    .is_skipped();
                if !skipped && (token.end > start || token.term < parser.eof) {
                    self.reduce_pos = token.end;
                }
                self.push_action(
                    target,
                    if skipped {
                        start
                    } else {
                        start.min(self.reduce_pos)
                    },
                    work,
                )?;
                self.pos = token.end;
            }
            ActionKind::Skip => self.pos = token.end,
        }
        self.shift_tracked_context(parser, token.term, start, work, tree, tokens)?;
        if usize::from(token.term) < parser.names.len() {
            tree.leaf(&mut self.roots, token.term, start..token.end);
        }
        Ok(())
    }

    fn reduce(
        &mut self,
        parser: &Parser,
        state: State,
        action: Action,
        work: &Work,
        tree: &mut TreeBuilder,
        tokens: &mut TokenCache<'_>,
    ) -> Result<(), ParseError> {
        let ActionKind::Reduce {
            term,
            depth,
            repeat,
            stay,
        } = action.kind()
        else {
            unreachable!("validated reduction");
        };
        let invalid = ParseError::InvalidTransition {
            offset: self.pos,
            state: self.state(),
        };
        let named = usize::from(term) < parser.names.len();
        let update = parser
            .context_tracker
            .as_ref()
            .and_then(|t| t.reduce.as_deref());
        if depth == 0 {
            let target = parser
                .reduction_goto(self.state(), term, self.pos, work, tokens)?
                .ok_or(invalid)?;
            if named {
                self.reduce_pos = self.pos;
            }
            self.push_action(target, self.reduce_pos, work)?;
            if named {
                tree.leaf(&mut self.roots, term, self.pos..self.pos);
            }
            return self.update_context(parser, update, term, self.reduce_pos, work, tokens);
        }

        let (base, from) = reduction_base(self.frames.len(), depth, stay).ok_or(invalid)?;
        let Frame {
            start, output_base, ..
        } = self.frames[base];
        let target = if stay {
            None
        } else {
            Some(
                parser
                    .reduction_goto(self.frames[from].state, term, self.pos, work, tokens)?
                    .ok_or(invalid)?,
            )
        };
        // A stay reduction leaves the base frame unchanged.
        let changed = base + usize::from(stay);
        if let Some(journal) = &mut self.trial_frames
            && changed < journal.start
        {
            // Pay for saving and restoring before changing any original frame.
            work.spend(self.pos, 2 * (journal.start - changed))?;
            journal
                .saved
                .extend((changed..journal.start).rev().map(|i| self.frames[i]));
            journal.start = changed;
        }
        self.frames.reduce_to(base, target, work, self.pos)?;
        // Recovery keeps recorded repeat groups until it has placed all
        // error markers. Other non-node reductions leave the roots unchanged.
        if named || (repeat && tree.records_repeats()) {
            if named && start == self.reduce_pos {
                self.reduce_pos = self.pos;
            }
            let end = if state.is_skipped() {
                self.pos
            } else {
                self.reduce_pos
            };
            if end < start || output_base.len > self.roots.len {
                return Err(invalid);
            }
            tree.reduce(
                &mut self.roots,
                output_base,
                term,
                start..end,
                self.pos,
                work,
            )?;
        }
        self.update_context(parser, update, term, start, work, tokens)
    }

    fn indent_hash(&self, parser: &Parser, tree: &TreeBuilder) -> Option<i64> {
        tree.indent.as_ref()?;
        Some(parser.context_tracker.as_ref()?.cold_hash.as_ref()?(
            self.context.as_ref()?,
        ))
    }

    fn close_fragment_markers(&self, parser: &Parser, tree: &mut TreeBuilder) {
        if tree.track_local_markers {
            tree.last_local_marker = self.marker_tail.kind(tree, self.roots);
        }
        if let Some(hash) = self.indent_hash(parser, tree) {
            tree.indent.as_mut().unwrap().close = Some((self.reduce_pos, hash));
        }
    }

    fn shift_tracked_context(
        &mut self,
        parser: &Parser,
        term: u16,
        start: usize,
        work: &Work,
        tree: &mut TreeBuilder,
        tokens: &mut TokenCache<'_>,
    ) -> Result<(), ParseError> {
        let before = self.indent_hash(parser, tree);
        self.update_context(
            parser,
            parser
                .context_tracker
                .as_ref()
                .and_then(|t| t.shift.as_deref()),
            term,
            start,
            work,
            tokens,
        )?;
        self.store_context_change(before, parser, tree, work)
    }

    fn store_context_change(
        &mut self,
        before: Option<i64>,
        parser: &Parser,
        tree: &mut TreeBuilder,
        work: &Work,
    ) -> Result<(), ParseError> {
        if let Some(old) = before {
            let new = self.indent_hash(parser, tree).unwrap();
            tree.indent_marker(
                &mut self.roots,
                self.reduce_pos,
                old,
                new,
                &mut self.marker_tail,
                work,
            )?;
        }
        Ok(())
    }

    fn update_context(
        &mut self,
        parser: &Parser,
        update: Option<&ContextUpdate>,
        term: u16,
        start: usize,
        work: &Work,
        tokens: &mut TokenCache<'_>,
    ) -> Result<(), ParseError> {
        if let Some(update) = update {
            let mut input = tokens.cursor(start, work);
            let next = update(term, &self.view(parser, work), &mut input)?;
            work.spend(self.pos, 0)?;
            if let Some(next) = next {
                self.context = Some(next);
            }
        }
        Ok(())
    }
}
