//! A fork shares an immutable history head. Only the winning path writes the
//! tape. Events contain checked LR geometry, never scanner or context callbacks.
use super::{
    ActionKind, Candidate, LOOKAHEAD_MARGIN, ParseError, Record, Recovery, Stack, State, Tape,
    Work, reduction_base,
};

#[derive(Clone, Copy)]
pub(super) struct Step {
    pos: usize,
    op: Op,
}

#[derive(Clone, Copy)]
enum Op {
    Split(usize),
    Observe(usize),
    Context {
        reduce_pos: usize,
        hash: i64,
        after_token: bool,
    },
    CloseContext(usize),
    Reuse {
        end: usize,
        object: usize,
    },
    Shift {
        push: bool,
        term: Option<u16>,
        start: usize,
        end: usize,
    },
    Reduce {
        term: Option<u16>,
        base: Option<usize>,
        start: usize,
        end: usize,
        ahead: usize,
    },
}

impl Step {
    pub(super) fn action(
        stack: &Stack,
        state: State,
        candidate: Candidate,
        recovery: &Recovery<'_, '_>,
    ) -> Result<Self, ParseError> {
        Self::ordinary(stack, state, candidate, recovery.parser, recovery.tokens)
    }

    pub(super) fn ordinary(
        stack: &Stack,
        state: State,
        (action, token): Candidate,
        parser: &crate::Parser,
        tokens: &crate::tokenize::TokenCache<'_>,
    ) -> Result<Self, ParseError> {
        let pos = stack.pos;
        let op = match action.kind() {
            ActionKind::Reduce {
                term,
                depth,
                repeat,
                stay,
            } => {
                let ahead = if pos.saturating_sub(stack.reduce_pos) > LOOKAHEAD_MARGIN {
                    let unit = tokens.utf16_offset(pos);
                    if unit.saturating_sub(tokens.utf16_offset(stack.reduce_pos)) > LOOKAHEAD_MARGIN
                    {
                        unit
                    } else {
                        0
                    }
                } else {
                    0
                };
                let named = usize::from(term) < parser.names.len();
                let base = if depth == 0 {
                    None
                } else {
                    Some(
                        reduction_base(stack.frames.len(), depth, stay)
                            .ok_or(ParseError::InvalidTransition {
                                offset: pos,
                                state: stack.state(),
                            })?
                            .0,
                    )
                };
                let start = base.map_or(pos, |i| stack.frames[i].start);
                let end =
                    if depth == 0 || state.is_skipped() || (named && start == stack.reduce_pos) {
                        pos
                    } else {
                        stack.reduce_pos
                    };
                Op::Reduce {
                    term: (named || (depth != 0 && repeat)).then_some(term),
                    base,
                    start,
                    end,
                    ahead,
                }
            }
            kind => Op::Shift {
                push: !matches!(kind, ActionKind::Skip),
                term: (!matches!(kind, ActionKind::Goto(_)) && token.term < parser.eof)
                    .then_some(token.term),
                start: tokens.lexical_start(pos),
                end: token.end,
            },
        };
        Ok(Self { pos, op })
    }

    pub(super) fn apply(self, tape: &mut Tape<'_>, work: &Work) -> Result<(), ParseError> {
        let pos = self.pos;
        work.spend(pos, 1)?;
        match self.op {
            Op::Context {
                reduce_pos,
                hash,
                after_token,
            } => {
                tape.change_hash(pos, reduce_pos, hash, after_token, work)?;
            }
            Op::CloseContext(reduce_pos) => tape.emit_context(pos, reduce_pos, work)?,
            Op::Reuse { end, object } => {
                tape.reuse_container(pos..end, object, work)?;
            }
            Op::Observe(end) => {
                tape.observe(end, pos, work)?;
            }
            Op::Split(reduce_pos) => {
                // Lezer copies only the trailing error and skipped suffix on
                // split. A sinking store cannot mutate an earlier local buffer.
                let mut off = tape.len();
                if tape.local_last().is_some_and(|r| r.id == 0) {
                    off -= 1;
                }
                while off > tape.local_base {
                    work.spend(pos, 1)?;
                    if tape.records[off - 1].end <= reduce_pos {
                        break;
                    }
                    off -= 1;
                }
                tape.local_base = off;
            }
            Op::Shift {
                push,
                term,
                start,
                end,
            } => {
                if push {
                    tape.push_base(pos, work)?;
                }
                if let Some(term) = term {
                    tape.append(
                        Record {
                            id: term.into(),
                            start,
                            end,
                            size: 1,
                        },
                        pos,
                        work,
                    )?;
                }
            }
            Op::Reduce {
                term,
                base,
                start,
                end,
                ahead,
            } => {
                let observed = ahead != 0 && tape.observe(ahead, pos, work)?;
                if let Some(base) = base {
                    if let Some(term) = term {
                        let first = match base.checked_sub(1) {
                            None => 0,
                            Some(i) if i < tape.prefix_bases.len() => tape.prefix_bases[i],
                            Some(i) => tape.bases[i - tape.prefix_bases.len()],
                        };
                        let size = tape.len() - first + 1;
                        tape.store(
                            Record {
                                id: term.into(),
                                start,
                                end,
                                size,
                            },
                            pos,
                            work,
                        )?;
                    }
                    tape.bases
                        .truncate(base.saturating_sub(tape.prefix_bases.len()));
                    tape.prefix_bases = &tape.prefix_bases[..base.min(tape.prefix_bases.len())];
                } else {
                    tape.push_base(pos, work)?;
                    if let Some(term) = term {
                        tape.append(
                            Record {
                                id: term.into(),
                                start,
                                end,
                                size: 1 + usize::from(observed),
                            },
                            pos,
                            work,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
pub(super) struct History {
    entries: Vec<(usize, Step)>,
    last_sweep_len: usize,
    discarded: bool,
}

impl History {
    // Bound speculative storage as well as the work spent on all contenders.
    // Use a power of two so metered vector growth also fits in one MiB.
    const MAX_ENTRIES: usize = 1 << ((1 << 20) / size_of::<(usize, Step)>()).ilog2();

    fn append(&mut self, head: &mut usize, event: Step, work: &Work) -> Result<(), ParseError> {
        if self.discarded {
            return Ok(());
        }
        if self.entries.len() == Self::MAX_ENTRIES {
            self.entries = Vec::new();
            self.discarded = true;
            return Ok(());
        }
        work.push(event.pos, &mut self.entries, (*head, event))?;
        *head = self.entries.len();
        Ok(())
    }

    fn replay(
        &self,
        mut head: usize,
        target: &mut Tape<'_>,
        at: usize,
        work: &Work,
    ) -> Result<(), ParseError> {
        let mut path = Vec::new();
        while head != 0 {
            work.push(at, &mut path, head - 1)?;
            head = self.entries[head - 1].0;
        }
        for i in path.into_iter().rev() {
            self.entries[i]
                .1
                .apply(target, work)
                .map_err(|error| error.map_offset(|_| at))?;
        }
        Ok(())
    }
}

impl Tape<'_> {
    pub(in super::super) fn start_history(&mut self) -> bool {
        if self.json || self.layout_work.is_some() {
            return false;
        }
        self.history.get_or_insert_with(History::default);
        true
    }

    // A long Go expression can keep several contenders alive until EOF. At
    // a round boundary the pruned frontier owns every remaining head. Commit
    // their common path, keep divergent live suffixes, and drop losing ones.
    pub(in super::super) fn compact_go_frontier(
        &mut self,
        live: &mut [super::super::Branch],
        pos: usize,
        work: &Work,
    ) -> Result<(), ParseError> {
        let Some(history) = &self.history else {
            return Ok(());
        };
        let len = history.entries.len();
        if len < history.last_sweep_len + History::MAX_ENTRIES / 2
            || live.len() < 2
            || live.len() > u16::BITS as usize
        {
            return Ok(());
        }
        let mut history = self.history.take().unwrap();
        work.spend(pos, 3 * len + 2 * live.len())?;
        let mut map = vec![0u32; len];
        for (i, b) in live.iter().enumerate() {
            if let Some(head) = b.stack.tape_head.checked_sub(1) {
                map[head] |= 1 << i;
            }
        }
        // Parents precede children. Propagate the set of live descendants
        // in reverse order, then reuse each mask cell for its new head ID.
        for (i, &(parent, _)) in history.entries.iter().enumerate().rev() {
            if parent != 0 {
                map[parent - 1] |= map[i];
            }
        }
        let all = (1u32 << live.len()) - 1;
        let mut keep = 0;
        for i in 0..len {
            let (parent, step) = history.entries[i];
            let mask = map[i];
            map[i] = if mask == all {
                step.apply(self, work)?;
                0
            } else if mask != 0 {
                let parent = parent.checked_sub(1).map_or(0, |p| map[p] as usize);
                history.entries[keep] = (parent, step);
                keep += 1;
                keep as u32
            } else {
                0
            };
        }
        for b in live {
            if let Some(head) = b.stack.tape_head.checked_sub(1) {
                b.stack.tape_head = map[head] as usize;
            }
        }
        history.entries.truncate(keep);
        history.last_sweep_len = keep;
        self.history = Some(history);
        Ok(())
    }

    pub(in super::super) fn has_history(&self) -> bool {
        self.history.is_some()
    }

    pub(in super::super) fn split_head(
        &mut self,
        branch: &mut super::super::Branch,
        work: &Work,
    ) -> Result<(), ParseError> {
        if let Some(history) = &mut self.history {
            history.append(
                &mut branch.stack.tape_head,
                Step {
                    pos: branch.stack.pos,
                    op: Op::Split(branch.stack.reduce_pos),
                },
                work,
            )?;
        }
        Ok(())
    }

    pub(in super::super) fn reuse_on_head(
        &mut self,
        head: &mut usize,
        start: usize,
        end: usize,
        object: usize,
        work: &Work,
    ) -> Result<(), ParseError> {
        if let Some(history) = &mut self.history {
            history.append(
                head,
                Step {
                    pos: start,
                    op: Op::Reuse { end, object },
                },
                work,
            )
        } else {
            self.reuse_container(start..end, object, work).map(|_| ())
        }
    }

    pub(in super::super) fn observe_head(
        &mut self,
        head: &mut usize,
        end: usize,
        pos: usize,
        work: &Work,
    ) -> Result<(), ParseError> {
        if let Some(history) = &mut self.history {
            history.append(
                head,
                Step {
                    pos,
                    op: Op::Observe(end),
                },
                work,
            )
        } else {
            self.observe(end, pos, work).map(|_| ())
        }
    }

    pub(super) fn context_on_head(
        &mut self,
        head: &mut usize,
        pos: usize,
        reduce_pos: usize,
        hash: i64,
        after_token: bool,
        work: &Work,
    ) -> Result<(), ParseError> {
        if let Some(history) = &mut self.history {
            history.append(
                head,
                Step {
                    pos,
                    op: Op::Context {
                        reduce_pos,
                        hash,
                        after_token,
                    },
                },
                work,
            )
        } else {
            self.change_hash(pos, reduce_pos, hash, after_token, work)
        }
    }

    pub(in super::super) fn close_context_on_head(
        &mut self,
        branch: &mut super::super::Branch,
        work: &Work,
    ) -> Result<(), ParseError> {
        if self.context_hash.is_none() {
            return Ok(());
        }
        let stack = &mut branch.stack;
        if let Some(history) = &mut self.history {
            history.append(
                &mut stack.tape_head,
                Step {
                    pos: stack.pos,
                    op: Op::CloseContext(stack.reduce_pos),
                },
                work,
            )
        } else {
            self.emit_context(stack.pos, stack.reduce_pos, work)
        }
    }

    pub(super) fn action_on_head(
        &mut self,
        branch: &mut super::super::Branch,
        state: State,
        action: Candidate,
        recovery: &Recovery<'_, '_>,
        work: &Work,
    ) -> Result<(), ParseError> {
        if let Some(history) = &mut self.history {
            if !history.discarded {
                let event = Step::action(&branch.stack, state, action, recovery)?;
                history.append(&mut branch.stack.tape_head, event, work)?;
            }
            Ok(())
        } else {
            self.action(&branch.stack, state, action, recovery, work)
        }
    }

    pub(in super::super) fn finish_head(
        &mut self,
        head: usize,
        at: usize,
        work: &Work,
    ) -> Result<bool, ParseError> {
        if let Some(history) = self.history.take() {
            if history.discarded {
                return Ok(false);
            }
            history.replay(head, self, at, work)?;
        }
        Ok(true)
    }

    pub(in super::super) fn stage_head(
        &self,
        head: usize,
        at: usize,
        work: &Work,
        shift_only: bool,
    ) -> Result<Option<Tape<'static>>, ParseError> {
        // Context-tracked cutoff closures need their forced-reduction markers too.
        if self.context_hash.is_some() && !shift_only {
            return Ok(None);
        }
        let Some(history) = self.history.as_ref().filter(|h| !h.discarded) else {
            return Ok(None);
        };
        debug_assert!(self.prefix.is_empty() && self.prefix_bases.is_empty());
        // The first replayed reduction can sink into skipped input, so this
        // stage owns its record prefix. It never clones the losing histories.
        work.spend(at, self.records.len() + self.bases.len() + 2)?;
        let mut tape = Tape {
            context_hash: self.context_hash,
            wast_capture: self.wast_capture,
            wast_old: self.wast_old.clone(),
            wast_stage: true,
            records: self.records.clone(),
            bases: self.bases.clone(),
            local_base: self.local_base,
            ahead: self.ahead,
            ..Tape::default()
        };
        history.replay(head, &mut tape, at, work)?;
        Ok(Some(tape))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(id: u16) -> Step {
        Step {
            pos: 2,
            op: Op::Shift {
                push: true,
                term: Some(id),
                start: 2,
                end: 3,
            },
        }
    }

    #[test]
    fn a_stage_and_a_checkpoint_cannot_copy_a_losing_path() {
        let mut tape = Tape::default();
        let work = Work::new(256);
        assert!(tape.start_history());
        let mut first = 0;
        let history = tape.history.as_mut().unwrap();
        history.append(&mut first, token(1), &work).unwrap();
        let mut winner = first;
        history.append(&mut first, token(2), &work).unwrap();
        history.append(&mut winner, token(3), &work).unwrap();
        assert!(tape.copy_within_budget(usize::MAX, true).is_none());
        assert!(tape.stage_head(winner, 3, &Work::new(0), false).is_err());
        let ids = |tape: &Tape<'_>| tape.records.iter().map(|r| r.id).collect::<Vec<_>>();
        let stage = tape.stage_head(winner, 3, &work, false).unwrap().unwrap();
        assert_eq!(ids(&stage), [1, 3]);
        assert!(tape.records.is_empty());
        assert!(tape.finish_head(winner, 3, &work).unwrap());
        assert!(tape.copy_within_budget(3, true).is_none());
        assert_eq!(ids(&tape.copy_within_budget(4, true).unwrap()), [1, 3]);
    }

    #[test]
    fn exceeding_the_history_storage_bound_drops_the_whole_optional_tape() {
        let mut tape = Tape::default();
        assert!(tape.start_history());
        let work = Work::new(4 * History::MAX_ENTRIES);
        let mut head = 0;
        for _ in 0..=History::MAX_ENTRIES {
            tape.history
                .as_mut()
                .unwrap()
                .append(&mut head, token(1), &work)
                .unwrap();
        }
        assert!(tape.history.as_ref().unwrap().entries.is_empty());
        assert!(tape.stage_head(head, 3, &work, false).unwrap().is_none());
        assert!(!tape.finish_head(head, 3, &work).unwrap());
    }
}
