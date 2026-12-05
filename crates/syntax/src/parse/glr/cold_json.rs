//! The ordinary cold JSON LR path has one writer and no prefix reuse.
//! Record actual LR actions, not a reconstruction from the named tree.

use super::{ActionKind, Candidate, Glr, ParseError, Recovery, Stack, State, Work, reduction_base};
use crate::{external::Source, tokenize::LOOKAHEAD_MARGIN, tree::json_cold::Record};

#[derive(Default)]
pub(super) struct Tape<'a> {
    // Only a cutoff closure borrows a prefix. Its reductions run at the
    // winner's end and can only append records, never sink into this prefix.
    prefix: &'a [Record],
    pub(super) records: Vec<Record>,
    // Counts tape records, including repeats and lookahead, not named nodes.
    prefix_bases: &'a [usize],
    bases: Vec<usize>,
    ahead: usize,
    cutoff_error: Option<bool>, // Audit only: at most one synthetic cutoff error.
}

impl Glr<'_, '_> {
    pub(super) fn enable_cold_json(&mut self) {
        if self.parser.json_recovery_id.is_some()
            && matches!(self.tokens.input_source(), Source::Units(_))
        {
            self.tokens.track_lookahead();
            self.cold_json = Some(Tape::default());
        }
    }
}

impl Tape<'_> {
    pub(super) fn staged(&self) -> Tape<'_> {
        debug_assert!(self.prefix.is_empty() && self.prefix_bases.is_empty());
        Tape {
            prefix: &self.records,
            prefix_bases: &self.bases,
            ahead: self.ahead,
            ..Tape::default()
        }
    }

    pub(super) fn build(
        &mut self,
        parser: &super::Parser,
        end: usize,
        work: &Work,
    ) -> Result<Option<super::SyntaxTree>, ParseError> {
        self.close(end, work)?;
        #[cfg(test)]
        if !self.prefix.is_empty() {
            STAGED_ROWS.with(|slot| {
                if let Some(mut rows) = slot.take() {
                    rows.extend_from_slice(self.prefix);
                    rows.extend_from_slice(&self.records);
                    slot.set(Some(rows));
                }
            });
        }
        crate::tree::json_cold::build(parser, [self.prefix, &self.records], end, work)
    }

    pub(super) fn audit_cutoff(&self) -> Option<Tape<'_>> {
        (self.ahead == 0 && self.records.len() <= crate::tree::json_recovery::STAGED_RECORD_LIMIT)
            .then(|| Tape {
                cutoff_error: Some(false),
                ..self.staged()
            })
    }

    pub(super) fn cutoff_error(&mut self, pos: usize, work: &Work) -> Result<bool, ParseError> {
        if self.cutoff_error != Some(false) {
            return Ok(false);
        }
        self.append(
            Record {
                id: 0,
                start: pos,
                end: pos,
                size: 1,
            },
            pos,
            work,
        )?;
        self.cutoff_error = Some(true);
        Ok(true)
    }

    pub(super) fn recorded_cutoff_error(&self) -> bool {
        self.cutoff_error == Some(true)
    }

    pub(super) fn audit_records(&self) -> [&[Record]; 2] {
        [self.prefix, &self.records]
    }

    pub(super) fn reuse_object(
        &mut self,
        span: std::ops::Range<usize>,
        reuse_index: usize,
        work: &Work,
    ) -> Result<usize, ParseError> {
        let index = self.len();
        self.push_base(span.start, work)?;
        self.append(
            Record {
                id: reuse_index,
                start: span.start,
                end: span.end,
                size: Record::REUSE,
            },
            span.end,
            work,
        )?;
        Ok(index)
    }

    fn len(&self) -> usize {
        self.prefix.len() + self.records.len()
    }

    fn append(&mut self, record: Record, pos: usize, work: &Work) -> Result<(), ParseError> {
        work.push(pos, &mut self.records, record)
    }

    pub(super) fn observe(
        &mut self,
        end: usize,
        pos: usize,
        work: &Work,
    ) -> Result<bool, ParseError> {
        if end <= self.ahead {
            return Ok(false);
        }
        self.emit_marker(pos, work)?;
        self.ahead = end;
        Ok(true)
    }

    pub(super) fn close(&mut self, pos: usize, work: &Work) -> Result<(), ParseError> {
        if self.ahead != 0 {
            self.emit_marker(pos, work)?;
        }
        Ok(())
    }

    fn emit_marker(&mut self, pos: usize, work: &Work) -> Result<(), ParseError> {
        work.spend(pos, 1)?;
        if self
            .records
            .last()
            .or(self.prefix.last())
            .is_none_or(|record| record.size != 0)
        {
            self.append(
                Record {
                    id: self.ahead,
                    start: pos,
                    end: pos,
                    size: 0,
                },
                pos,
                work,
            )?;
        }
        Ok(())
    }

    fn push_base(&mut self, pos: usize, work: &Work) -> Result<(), ParseError> {
        let len = self.len();
        work.push(pos, &mut self.bases, len)
    }

    fn store(&mut self, mut record: Record, pos: usize, work: &Work) -> Result<(), ParseError> {
        let mut at = self.records.len();
        if pos != record.end {
            debug_assert!(self.prefix.is_empty(), "cutoff reductions only append");
            let mut move_nodes = false;
            while at > 0 {
                work.spend(pos, 1)?;
                let prior = self.records[at - 1];
                if prior.end <= record.end {
                    break;
                }
                move_nodes |= prior.size != 0;
                at -= 1;
            }
            if move_nodes {
                let moved = self.records.len() - at;
                work.spend(pos, moved)?;
                record.size = record.size.saturating_sub(moved).max(1);
                // Open a slot before the skipped suffix, in the same order as
                // LR's sinking store. Charge both shift and final write first.
                self.append(record, pos, work)?;
                self.records[at..].rotate_right(1);
                return Ok(());
            }
        }
        self.append(record, pos, work)
    }

    pub(super) fn action(
        &mut self,
        stack: &Stack,
        state: State,
        (action, token): Candidate,
        recovery: &Recovery<'_, '_>,
    ) -> Result<(), ParseError> {
        let parser = recovery.parser;
        let work = recovery.work;
        let pos = stack.pos;
        work.spend(pos, 1)?;
        debug_assert_eq!(
            self.prefix_bases.len() + self.bases.len() + 1,
            stack.frames.len()
        );
        let kind = action.kind();
        match kind {
            ActionKind::Reduce {
                term,
                depth,
                repeat,
                stay,
            } => {
                let lookahead = pos.saturating_sub(stack.reduce_pos) > LOOKAHEAD_MARGIN
                    && self.observe(pos, pos, work)?;
                let named = usize::from(term) < parser.names.len();
                if depth == 0 {
                    self.push_base(pos, work)?;
                    if named {
                        self.append(
                            Record {
                                id: usize::from(term),
                                start: pos,
                                end: pos,
                                size: 1 + usize::from(lookahead),
                            },
                            pos,
                            work,
                        )?;
                    }
                } else if let Some((base, _)) = reduction_base(stack.frames.len(), depth, stay) {
                    let start = stack.frames[base].start;
                    if named || repeat {
                        let end = if state.is_skipped() || (named && start == stack.reduce_pos) {
                            pos
                        } else {
                            stack.reduce_pos
                        };
                        // `bases[0]` belongs to the first pushed frame;
                        // the synthetic start frame has base zero.
                        let first = match base.checked_sub(1) {
                            None => 0,
                            Some(index) if index < self.prefix_bases.len() => {
                                self.prefix_bases[index]
                            }
                            Some(index) => self.bases[index - self.prefix_bases.len()],
                        };
                        let size = self.len() - first + 1;
                        self.store(
                            Record {
                                id: usize::from(term),
                                start,
                                end,
                                size,
                            },
                            pos,
                            work,
                        )?;
                    }
                    self.bases
                        .truncate(base.saturating_sub(self.prefix_bases.len()));
                    self.prefix_bases = &self.prefix_bases[..base.min(self.prefix_bases.len())];
                }
            }
            ActionKind::Shift(_) | ActionKind::Skip | ActionKind::Goto(_) => {
                if !matches!(kind, ActionKind::Skip) {
                    self.push_base(pos, work)?;
                }
                if !matches!(kind, ActionKind::Goto(_)) && token.term < parser.eof {
                    self.append(
                        Record {
                            id: usize::from(token.term),
                            start: pos,
                            end: token.end,
                            size: 1,
                        },
                        pos,
                        work,
                    )?;
                }
            }
        }
        Ok(())
    }
}

impl Recovery<'_, '_> {
    pub(super) fn apply_cold_ordinary(
        &mut self,
        mut tape: Option<&mut Tape<'_>>,
        mut capture: Option<&mut super::json_capture::Capture>,
        branch: &mut super::Branch,
        state: State,
        action: Candidate,
        work_before: usize,
    ) -> Result<(), ParseError> {
        if let Some(tape) = tape.as_deref_mut() {
            let before = self.work.remaining();
            tape.action(&branch.stack, state, action, self)?;
            if let Some(capture) = &mut capture {
                capture.cold_tape_work += before - self.work.remaining();
            }
        }
        let marker_ids = |capture: &super::json_capture::Capture| {
            capture
                .staged_claims()
                .map(|claim| claim.and_then(|c| c.node))
        };
        let prior = capture.as_deref().filter(|c| c.is_staged()).map(marker_ids);
        self.apply_ordinary(capture.as_deref_mut(), branch, state, action, work_before)?;
        if let (Some(capture), Some(prior)) = (capture, prior) {
            let mut markers = capture.tape_objects;
            for (i, claim) in capture.staged_claims().into_iter().enumerate() {
                if let Some(closure) = claim.filter(|closure| closure.node != prior[i]) {
                    // Clear a replaced claim's marker unless the new closure
                    // is linked to an exact record on the ordinary tape.
                    markers[i] = tape.as_deref().and_then(|tape| {
                        let record = tape.records.last()?;
                        (record.id == usize::from(crate::tree::json_recovery::OBJECT)
                            && (record.start..record.end) == closure.span)
                            .then_some(tape.records.len() - 1)
                    });
                }
            }
            capture.tape_objects = markers;
        }
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static STAGED_ROWS: std::cell::Cell<Option<Vec<Record>>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
mod tests;
