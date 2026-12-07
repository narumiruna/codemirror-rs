use std::{cmp::Reverse, collections::HashSet, ops::Range};

use super::cold_tape::Tape;
use super::{
    super::{TrialFrames, reduction_base},
    ActionKind, ActionLimit, Branch, CUT_DEPTH, Candidate, FrameComparison, GlrMode, MAX_BRANCHES,
    MAX_STACK_DEPTH, ParseError, Parser, Position, State, SyntaxTree, Token, TokenCache,
    TreeBuilder, Work,
};
use crate::{action, tree::Roots};

pub(super) const DISTANCE: usize = 5;
const CUT_TO: usize = 2000 + 1;
const REDUCE_COST: i64 = 100;
const DELETE_COST: i64 = 190;
const INSERT_COST: i64 = 200;
const MAX_INSERTS: usize = 4;
const MAX_FORCED_REDUCTIONS: usize = 10;
// Upstream counts words in its stack of triplets, excluding the start frame.
const DAMPEN_INSERT_DEPTH: usize = 40;
const MAX_INSERT_DEPTH: usize = 100;
pub(super) const MIN_LARGE_REDUCTION: usize = 2000; // UTF-16 units
const MAX_LARGE_REDUCTION_COUNT: usize = 300;

// Lezer 1.4.13 counts reductions across the parse, not per branch.
#[derive(Clone, Copy, Default)]
pub(super) struct LargeReductions {
    start: Option<usize>, // Byte offsets preserve equality and order.
    size: usize,
    count: usize,
}

impl LargeReductions {
    pub(super) fn needs_unwind(&self) -> bool {
        self.count > MAX_LARGE_REDUCTION_COUNT
    }

    fn record(&mut self, start: usize, size: usize) {
        if size < MIN_LARGE_REDUCTION {
            return;
        }
        if self.start == Some(start) {
            self.count += 1;
        } else if self.size < size {
            self.start = Some(start);
            self.count = 1;
        } else {
            return;
        }
        self.size = size;
    }
}

impl Parser {
    /// Parse the complete input with bounded error recovery.
    ///
    /// Uses the GLR engine and places error nodes in the result. A missing
    /// shift or forced reduction can add a zero-width marker; deletion marks
    /// the range of a token or one unrecognized Unicode scalar. A supplementary
    /// scalar uses two recovery steps, but the parser never scans inside it.
    /// A deleted named token is a child of its marker. Consecutive markers in a frame
    /// can coalesce. Recorded repeat groups and long tokenizer lookahead
    /// can separate error markers. Neither appears in the final tree.
    /// Insertion runs the shift hook for the missing term. Deletion does not
    /// run a hook. A forced reduction runs the ordinary reduce hook.
    ///
    /// The search is based on `@lezer/lr` 1.4.13, not a full port. It tries up
    /// to four insertions and ten forced reductions per stopped branch, then
    /// uses score-based pruning for a window of five advances of the
    /// reduction position. Insertions use actual shift or goto entries in
    /// the regular action list, not skip actions. Reductions use exact
    /// gotos. At 2800 pushed frames, if default reductions have not reduced
    /// the depth, the parser tries forced reductions to cut the stack to
    /// 2000 pushed frames. There is no backup reduction search. The parser
    /// uses Rust GLR stack equality, not buffer sizes.
    ///
    /// At EOF, it tries forced reductions but not insertions. If the winning
    /// trial spent all ten reductions and its stack shrank, only that branch
    /// can run more forced reductions. Each further batch of ten must shrink
    /// the stack to allow another batch, except for Java, which uses the
    /// existing work and progress budgets to bound this final pass. If the branch cannot finish, it
    /// returns partial output under the normal top node and adds an EOF marker
    /// unless the active frame's last output record is an error. The root spans
    /// the complete input.
    ///
    /// Hook errors and invalid ordinary transitions are not repaired. All
    /// branches share a work budget. Forks inherit the progress budget and
    /// only input consumption resets it. The parser limits the GLR frontier
    /// to 32 branches and each stack to 2800 frames, with one extra frame
    /// only for a consuming shift with an applicable positive-depth reduction.
    /// It limits trial actions to 32 even though it follows only the first one.
    /// Exceeding these limits returns [`ParseError::LimitExceeded`]. This mode
    /// neither uses nor creates incremental checkpoints.
    pub fn parse_recovering(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.run_glr(source, GlrMode::Recovering)
    }
}

pub(super) struct Stopped {
    pub(super) branch: Branch,
    pub(super) token: Option<Token>,
}

enum Trial {
    Advanced,
    Stopped,
    Exhausted,
}

pub(super) struct Recovery<'a, 'input> {
    pub(super) parser: &'a Parser,
    pub(super) work: &'a Work,
    pub(super) tree: &'a mut TreeBuilder,
    pub(super) tokens: &'a mut TokenCache<'input>,
    pub(super) large_reductions: Option<&'a mut LargeReductions>,
}

impl Recovery<'_, '_> {
    pub(super) fn apply(
        &mut self,
        branch: &mut Branch,
        state: State,
        candidate: Candidate,
    ) -> Result<(), ParseError> {
        let start = if self.large_reductions.is_some()
            && let ActionKind::Reduce { term, depth, stay, .. } = candidate.0.kind()
            && depth > 0
            // Only repeat terms have anonymous node types. A term with no
            // node type (past EOF) is not anonymous either.
            && (usize::from(term) < self.parser.names.len() || term > self.parser.eof)
        {
            reduction_base(branch.stack.frames.len(), depth, stay)
                .map(|(base, _)| branch.stack.frames[base].start)
        } else {
            None
        };
        branch.apply(
            self.parser,
            state,
            candidate,
            self.work,
            self.tree,
            self.tokens,
        )?;
        // Keep updates from discarded recovery trials. Use the final reduction
        // position because applying the action can move it past skipped input.
        let end = branch.stack.reduce_pos;
        if let Some(start) = start
            && end.saturating_sub(start) >= MIN_LARGE_REDUCTION
            && let Some(reductions) = &mut self.large_reductions
        {
            reductions.record(
                start,
                self.tokens.utf16_offset(end) - self.tokens.utf16_offset(start),
            );
        }
        Ok(())
    }

    pub(super) fn unwind_large_reductions(
        &mut self,
        branch: &mut Branch,
    ) -> Result<bool, ParseError> {
        if self
            .large_reductions
            .as_ref()
            .is_none_or(|r| !r.needs_unwind())
        {
            return Ok(false);
        }
        // Force once before testing the stack start. Each reduction can move
        // the tracked start earlier, so read it again after each action.
        while self.force_reduce(branch, true, None)? && branch.stack.frames.len() > 1 {
            let top = branch.stack.frames.last().expect("pushed frame");
            let start = self
                .large_reductions
                .as_ref()
                .and_then(|r| r.start)
                .expect("tracked start");
            if top.start < start {
                break;
            }
        }
        let reductions = self.large_reductions.as_mut().expect("enabled counter");
        reductions.count = 0;
        reductions.size = 0;
        Ok(true)
    }

    pub(super) fn run(
        &mut self,
        position: usize,
        stopped: Vec<Stopped>,
        advanced: &mut Vec<Branch>,
        fork_budget: Option<&Work>,
        journal_force_trial: bool,
    ) -> Result<Option<Roots>, ParseError> {
        let mut restarted = false;
        let mut finished: Option<(Branch, bool)> = None;
        for Stopped { mut branch, token } in stopped {
            if branch.delete_tail {
                // The marker already spans the scalar. Give this branch the
                // second delete cost and prune pass without running LR actions.
                self.work.spend(position, 1)?;
                branch.idle.spend(position, 1)?;
                branch.delete_tail = false;
                branch.score = branch.score.saturating_sub(DELETE_COST);
                self.keep(branch, advanced)?;
                continue;
            }
            if self.dead_end(&branch) {
                if restarted && !self.tokens.at_eof(position) {
                    continue;
                }
                if !restarted {
                    restarted = true;
                    self.mark(&mut branch, position..position, None);
                    branch.stack.frames.pop();
                    if self.advance(&mut branch)? {
                        self.keep(branch, advanced)?;
                        continue;
                    }
                }
            }
            if self.tokens.at_eof(position) {
                let depth = branch.stack.frames.len();
                let trial = self.trial(&mut branch)?;
                if finished
                    .as_ref()
                    .is_none_or(|(best, _)| best.score < branch.score)
                {
                    let unwind =
                        matches!(trial, Trial::Exhausted) && branch.stack.frames.len() < depth;
                    finished = Some((branch, unwind));
                }
                continue;
            }
            if self.state(&branch).forced_reduce.is_some() {
                // A context-free trial can restore its changed frames instead
                // of copying the whole stack, including for a failed repair.
                if journal_force_trial {
                    if let Some(fork) = self.trial_in_place(&mut branch)? {
                        self.keep(fork, advanced)?;
                    }
                } else {
                    let mut fork = branch.round_fork(self.work, fork_budget)?;
                    if matches!(self.trial(&mut fork)?, Trial::Advanced) {
                        self.keep(fork, advanced)?;
                    }
                }
            }
            let lookahead = token.map_or(0, |token| token.term);
            for (term, target) in self.insertions(&branch, lookahead)? {
                let mut insert = branch.round_fork(self.work, fork_budget)?;
                insert.idle.spend(position, 1)?;
                insert.stack.push_action(target, position, self.work)?;
                self.mark(&mut insert, position..position, None);
                insert.stack.shift_tracked_context(
                    self.parser,
                    term,
                    position,
                    self.work,
                    self.tree,
                    self.tokens,
                )?;
                insert.stack.reduce_pos = position;
                insert.score = insert.score.saturating_sub(INSERT_COST);
                if self.advance(&mut insert)? {
                    self.keep(insert, advanced)?;
                }
            }
            let (end, deleted) = match token.filter(|token| token.end > position) {
                Some(token) => (
                    token.end,
                    (usize::from(token.term) < self.parser.names.len()).then_some(token.term),
                ),
                None => {
                    let (end, delete_tail) = self.tokens.skip_bad_unit(position);
                    branch.delete_tail = delete_tail;
                    (end, None)
                }
            };
            self.mark(&mut branch, position..end, deleted);
            branch.stack.pos = end;
            branch.stack.reduce_pos = end;
            branch.idle = self.parser.progress_budget(branch.stack.frames.len());
            branch.score = branch.score.saturating_sub(DELETE_COST);
            self.keep(branch, advanced)?;
        }
        let Some((mut branch, unwind)) = finished else {
            return Ok(None);
        };
        if unwind {
            self.finish_eof(&mut branch)?;
        }
        if !self.state(&branch).is_accepting() {
            self.mark(&mut branch, position..position, None);
        }
        branch.stack.close_fragment_markers(self.parser, self.tree);
        Ok(Some(branch.stack.roots))
    }

    fn state(&self, branch: &Branch) -> State {
        self.parser
            .tables
            .state(branch.stack.state())
            .expect("validated state")
    }

    fn dead_end(&self, branch: &Branch) -> bool {
        let state = self.state(branch);
        branch.stack.frames.len() == 2
            && state.default_reduce.is_none()
            && self.parser.tables.state_data[state.actions_offset as usize] == u16::MAX
    }

    fn mark(&mut self, branch: &mut Branch, range: Range<usize>, deleted: Option<u16>) {
        branch.records_match_buffer = false;
        let stack = &mut branch.stack;
        let frame_base = stack.frames.last().expect("start frame").output_base.len;
        self.tree
            .error(&mut stack.roots, frame_base, range, deleted);
    }

    fn insertions(&self, branch: &Branch, lookahead: u16) -> Result<Vec<(u16, u16)>, ParseError> {
        let depth = branch.stack.frames.len() - 1;
        if depth >= MAX_INSERT_DEPTH {
            return Ok(Vec::new());
        }
        let tables = &self.parser.tables;
        let position = branch.stack.pos;
        let mut next = if let Some(index) = &self.parser.transitions {
            let entries = &index.repair(branch.stack.state()).insertions;
            self.work.spend(position, 1 + entries.len())?;
            entries.clone()
        } else {
            let mut seen = HashSet::new();
            let mut next = Vec::new();
            for (term, action) in action::entries(
                &tables.state_data,
                self.state(branch).actions_offset as usize,
            ) {
                self.work.spend(position, 1)?;
                let Some(term) = term.filter(|&term| self.parser.is_token_term(term)) else {
                    continue;
                };
                let (ActionKind::Shift(target) | ActionKind::Goto(target)) = action.kind() else {
                    continue;
                };
                if seen.insert(target) {
                    next.push((term, target));
                }
            }
            next
        };
        let many = next.len() > MAX_INSERTS;
        next.retain(|&(_, target)| target != branch.stack.state());
        if !many && depth < DAMPEN_INSERT_DEPTH {
            return Ok(next);
        }
        let mut best = Vec::new();
        for &(term, target) in &next {
            self.work.spend(position, 1)?;
            let state = tables.state(target).expect("validated shift target");
            if self
                .parser
                .probe_action(target, state, lookahead, position, self.work)?
                .is_some()
            {
                best.push((term, target));
                if best.len() == MAX_INSERTS {
                    return Ok(best);
                }
            }
        }
        if depth < DAMPEN_INSERT_DEPTH {
            for entry in next {
                if !best.contains(&entry) {
                    best.push(entry);
                    if best.len() == MAX_INSERTS {
                        break;
                    }
                }
            }
        }
        Ok(best)
    }

    // A trial takes the first ordinary action until it consumes input or stalls.
    fn advance(&mut self, branch: &mut Branch) -> Result<bool, ParseError> {
        let position = branch.stack.pos;
        let mut actions = Vec::new();
        loop {
            self.work.spend(position, 1)?;
            branch.idle.spend(position, 1)?;
            let state = self.state(branch);
            let candidate = if let Some(action) = state.default_reduce {
                (
                    action,
                    Token {
                        term: self.parser.eof,
                        end: position,
                    },
                )
            } else {
                let scan = self.tokens.actions(
                    &branch.stack.view(self.parser, self.work),
                    state,
                    ActionLimit::Split(MAX_BRANCHES),
                    &mut actions,
                )?;
                branch.observe_lookahead(scan.lookahead, self.work, self.tree)?;
                let Some(&first) = actions.first() else {
                    return Ok(false);
                };
                first
            };
            branch
                .stack
                .check_action_depth(self.parser, candidate, self.work)?;
            self.apply(branch, state, candidate)?;
            if branch.stack.pos > position {
                return Ok(true);
            }
        }
    }

    pub(super) fn cut_stack(&mut self, branch: &mut Branch) -> Result<State, ParseError> {
        debug_assert_eq!(branch.stack.frames.len(), CUT_DEPTH);
        while branch.stack.frames.len() > CUT_TO && self.force_reduce(branch, true, None)? {}
        if branch.stack.frames.len() > MAX_STACK_DEPTH {
            return Err(ParseError::LimitExceeded {
                offset: branch.stack.pos,
            });
        }
        Ok(self.state(branch))
    }

    fn trial_in_place(&mut self, branch: &mut Branch) -> Result<Option<Branch>, ParseError> {
        debug_assert!(branch.stack.context.is_none());
        debug_assert!(branch.stack.trial_frames.is_none());
        let pos = branch.stack.pos;
        self.work.spend(pos, 1)?;
        let reduce_pos = branch.stack.reduce_pos;
        let roots = branch.stack.roots;
        let idle = branch.idle.clone();
        let score = branch.score;
        let records = std::mem::take(&mut branch.records);
        let lookahead = branch.lookahead;
        let json_opening = branch.json_opening;
        branch.stack.trial_frames = Some(TrialFrames {
            start: branch.stack.frames.len(),
            saved: Vec::new(),
        });

        let result = self.trial(branch);
        let journal = branch
            .stack
            .trial_frames
            .take()
            .expect("active force trial");
        let candidate = match result {
            Ok(Trial::Advanced) => branch.fork(self.work).map(|mut fork| {
                // This trial already started with a fresh local record count.
                fork.records = branch.records;
                Some(fork)
            }),
            Ok(_) => Ok(None),
            Err(error) => Err(error),
        };
        // Restore the stopped branch for insertion and deletion. The tree
        // arena, token cache, and parse-wide reduction counts stay shared.
        branch.stack.frames.truncate(journal.start);
        branch.stack.frames.extend(journal.saved.into_iter().rev());
        branch.stack.pos = pos;
        branch.stack.reduce_pos = reduce_pos;
        branch.stack.roots = roots;
        branch.idle = idle;
        branch.score = score;
        branch.records = records;
        branch.lookahead = lookahead;
        branch.json_opening = json_opening;
        candidate
    }

    fn trial(&mut self, branch: &mut Branch) -> Result<Trial, ParseError> {
        for _ in 0..MAX_FORCED_REDUCTIONS {
            if !self.force_reduce(branch, false, None)? {
                return Ok(Trial::Stopped);
            }
            if self.advance(branch)? {
                return Ok(Trial::Advanced);
            }
        }
        Ok(Trial::Exhausted)
    }

    pub(super) fn close_at_cutoff(
        &mut self,
        branch: &mut Branch,
        tape: &mut Option<Tape<'_>>,
    ) -> Result<bool, ParseError> {
        let accepting = self.force_close_at_cutoff(branch, tape)?;
        if !accepting {
            let at = branch.stack.pos;
            if let Some(writer) = tape
                && !writer.forced_error(at, false, self.work)?
            {
                *tape = None;
            }
            self.mark(branch, at..at, None);
        }
        Ok(accepting)
    }

    // Close only the staged branch. A forced reduction can add an empty error
    // node even in strict mode. Do not scan or try deletion or insertion.
    pub(super) fn force_close_at_cutoff(
        &mut self,
        branch: &mut Branch,
        tape: &mut Option<Tape<'_>>,
    ) -> Result<bool, ParseError> {
        while !self.state(branch).is_accepting() {
            if !self.force_reduce(branch, false, Some(tape))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // As in Lezer's forceAll, use only the forced slot after score selection.
    // Java can take a batch of reductions without shrinking the stack. Keep
    // going on that branch within the existing work and progress budgets.
    fn finish_eof(&mut self, branch: &mut Branch) -> Result<(), ParseError> {
        loop {
            let depth = branch.stack.frames.len();
            for _ in 0..MAX_FORCED_REDUCTIONS {
                if !self.force_reduce(branch, false, None)? {
                    return Ok(());
                }
            }
            if !self.parser.prune_recovery_frontier && branch.stack.frames.len() >= depth {
                return Ok(());
            }
        }
    }

    fn force_reduce(
        &mut self,
        branch: &mut Branch,
        before_scan: bool,
        tape: Option<&mut Option<Tape<'_>>>,
    ) -> Result<bool, ParseError> {
        let position = branch.stack.pos;
        self.work.spend(position, 1)?;
        let state = self.state(branch);
        if !before_scan && self.tokens.at_eof(position) && state.is_accepting() {
            return Ok(false);
        }
        let Some(mut action) = state.forced_reduce else {
            return Ok(false);
        };
        let ActionKind::Reduce {
            term, depth, stay, ..
        } = action.kind()
        else {
            unreachable!("validated reduction")
        };
        let base = reduction_base(branch.stack.frames.len(), depth, stay);
        let mut reachable = base.is_some();
        if let Some((_, from)) = base
            && !stay
        {
            let source = branch.stack.frames[from].state;
            // A repair trial or a staged close can share the exact goto
            // with the reduction below. Keep the stack-cut check unchanged.
            let cached_close = tape.is_some() && self.tokens.reduction_gotos.is_some();
            let target = if !before_scan
                && (self.parser.prune_recovery_frontier
                    || cached_close
                    || self.parser.forward_unit_fragments
                    || self.parser.stock_go_context())
            {
                self.parser
                    .reduction_goto(source, term, position, self.work, self.tokens)?
            } else {
                self.parser.strict_goto(source, term, position, self.work)?
            };
            reachable = target.is_some();
        }
        let mut ordinary = state.default_reduce == Some(action);
        if !ordinary && let Some(index) = &self.parser.transitions {
            self.work.spend(position, 1)?;
            ordinary = index.repair(branch.stack.state()).ordinary_force;
        } else if !ordinary {
            for (term, candidate) in action::entries(
                &self.parser.tables.state_data,
                state.actions_offset as usize,
            ) {
                self.work.spend(position, 1)?;
                if term.is_some() && action == candidate {
                    ordinary = true;
                    break;
                }
            }
        }
        branch.idle.spend(position, 1)?;
        if !reachable {
            if ordinary {
                return Ok(false);
            }
            let Some(backup) = self.alternate_reduction(branch)? else {
                return Ok(false);
            };
            action = backup;
        }
        branch.stack.check_depth(action)?;
        let mut fresh_error = false;
        if !ordinary {
            let before = self.tree.node_count();
            self.mark(branch, position..position, None);
            fresh_error = self.tree.node_count() == before + 1;
            branch.score = branch.score.saturating_sub(REDUCE_COST);
        }
        branch.stack.reduce_pos = position;
        if branch.json_opening.is_some()
            && matches!(
                action.kind(),
                ActionKind::Reduce {
                    term: crate::tree::json_recovery::OBJECT,
                    ..
                }
            )
        {
            // Only an ordinary Object close can finish an open claim.
            branch.json_opening = None;
        }
        let candidate = (
            action,
            Token {
                term: self.parser.eof,
                end: position,
            },
        );
        if let Some(tape) = tape
            && let Some(writer) = tape
        {
            if ordinary || writer.forced_error(position, fresh_error, self.work)? {
                writer.action(&branch.stack, state, candidate, self, self.work)?;
            } else {
                *tape = None;
            }
        }
        self.apply(branch, state, candidate)?;
        Ok(true)
    }

    // A forced slot can name a rule with no goto from this stack. Follow
    // shift edges in table order to find a reduction of existing frames.
    fn alternate_reduction(&self, branch: &Branch) -> Result<Option<crate::Action>, ParseError> {
        let tables = &self.parser.tables;
        let actions = |id| {
            let s = tables.state(id).expect("validated state");
            s.default_reduce.into_iter().chain(
                action::entries(&tables.state_data, s.actions_offset as usize)
                    .filter_map(|(term, action)| term.map(|_| action)),
            )
        };
        let position = branch.stack.pos;
        let start = branch.stack.state();
        let mut seen = HashSet::from([start]);
        let mut path = vec![actions(start)];
        while let Some(edges) = path.last_mut() {
            let Some(edge) = edges.next() else {
                path.pop();
                continue;
            };
            self.work.spend(position, 1)?;
            match edge.kind() {
                ActionKind::Shift(next) if seen.insert(next) => path.push(actions(next)),
                ActionKind::Reduce {
                    term,
                    depth,
                    repeat: false,
                    stay: false,
                } => {
                    let Some(depth) = usize::from(depth).checked_sub(path.len() - 1) else {
                        continue;
                    };
                    if depth > 1
                        && let Some(index) = branch.stack.frames.len().checked_sub(depth + 1)
                        && self
                            .parser
                            .strict_goto(
                                branch.stack.frames[index].state,
                                term,
                                position,
                                self.work,
                            )?
                            .is_some()
                    {
                        return Ok(Some(crate::Action::reduction(term, depth as u16)));
                    }
                }
                _ => {}
            }
        }
        Ok(None)
    }

    fn keep(&self, branch: Branch, advanced: &mut Vec<Branch>) -> Result<(), ParseError> {
        let position = branch.stack.pos;
        let tracker = self.parser.context_tracker.as_ref();
        let compare_starts = tracker.is_some_and(|tracker| tracker.reduce_reads_start);
        let compare_states = tracker.is_some_and(|tracker| tracker.recovery_state_dedup);
        for other in advanced.iter_mut() {
            let same = if compare_states {
                branch.same_recovery_state(other, self.work)?
            } else {
                branch.equivalent(
                    other,
                    position,
                    self.work,
                    compare_starts,
                    FrameComparison::Precharged,
                )?
            };
            if same {
                if branch.score > other.score {
                    *other = branch;
                }
                return Ok(());
            }
        }
        if !self.parser.cpp_recovery_profile && advanced.len() == MAX_BRANCHES {
            let (index, worst) = advanced
                .iter()
                .enumerate()
                .rev()
                .min_by_key(|(_, branch)| branch.score)
                .expect("nonempty frontier");
            if branch.score <= worst.score {
                return Ok(());
            }
            self.work.spend(position, advanced.len() - index)?;
            advanced.remove(index);
        }
        advanced.push(branch);
        Ok(())
    }
}

pub(super) fn prune(advanced: &mut Vec<Branch>, distance: usize, cursor: Position) -> usize {
    let keep = if distance == 1 { 1 } else { distance * 3 };
    if advanced.len() > keep {
        advanced.sort_by_key(|branch| Reverse(branch.score));
        advanced.truncate(keep);
    }
    distance
        - usize::from(
            advanced
                .iter()
                .any(|branch| branch.position(branch.stack.reduce_pos) > cursor),
        )
}
