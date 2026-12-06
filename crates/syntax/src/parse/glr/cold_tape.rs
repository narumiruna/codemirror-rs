//! Record actual LR actions for cold tree construction. Only the ordinary
//! single-writer path records a live tape. JSON can also close a private copy.

use super::{
    ActionKind, Candidate, Glr, GlrMode, ParseError, Recovery, Stack, State, Work, reduction_base,
};
use crate::{external::Source, tokenize::LOOKAHEAD_MARGIN, tree::cold::Record};

const MAX_OPTIONAL_LAYOUT_WORK: usize = 1 << 20;

#[derive(Clone, Default)]
pub(super) struct Tape<'a> {
    json: bool,
    // Only a JSON cutoff closure borrows a prefix. Its reductions run at the
    // winner's end and can only append records, never sink into this prefix.
    prefix: &'a [Record],
    pub(super) records: Vec<Record>,
    // Counts tape records, including repeats and lookahead, not named nodes.
    prefix_bases: &'a [usize],
    bases: Vec<usize>,
    ahead: usize,
    context_hash: Option<i64>,
    layout_work: Option<Work>,
    cutoff_error: Option<bool>, // Audit only: at most one synthetic cutoff error.
}

impl Glr<'_, '_> {
    pub(super) fn enable_cold_json(&mut self) {
        if self.parser.json_recovery_id.is_some()
            && matches!(
                self.tokens.input_source(),
                Source::Units(_) | Source::Ranged(_)
            )
        {
            self.enable_cold_tape(true);
        }
    }

    fn supports_cold_lr(&self) -> bool {
        // Only use deterministic token hooks. Strict trackers must supply
        // the hash from the pinned grammar to place context markers.
        self.parser.context_tracker.as_ref().is_none_or(|tracker| {
            tracker.deterministic
                && (tracker.token_cache_ignores_context || tracker.cold_hash.is_some())
        }) && self.parser.tokenizers.iter().all(|tokenizer| {
            !matches!(tokenizer, crate::Tokenizer::External(hook) if !hook.deterministic)
        })
    }

    pub(super) fn enable_cold_strict_lr(&mut self) {
        if self.supports_cold_lr() {
            self.enable_cold_strict_units();
        }
    }

    pub(super) fn try_cold_recovering_layout(&mut self) {
        if self.mode == GlrMode::Recovering && self.supports_cold_lr() {
            self.enable_cold_tape(false);
            let cap = self.work.remaining().min(MAX_OPTIONAL_LAYOUT_WORK);
            self.cold_tape
                .as_mut()
                .expect("just enabled the tape")
                .layout_work = Some(Work::new(cap));
        }
    }

    pub(super) fn enable_cold_strict_units(&mut self) {
        if self.mode == GlrMode::EditorStrict
            && matches!(
                self.tokens.input_source(),
                Source::Units(_) | Source::Ranged(_)
            )
        {
            self.enable_cold_tape(false);
        }
    }

    fn enable_cold_tape(&mut self, json: bool) {
        self.tokens.track_lookahead();
        let context_hash = self.parser.context_tracker.as_ref().and_then(|tracker| {
            if json || tracker.token_cache_ignores_context {
                return None;
            }
            tracker.cold_hash.as_ref().map(|hash| hash(&tracker.start))
        });
        self.cold_tape = Some(Tape {
            json,
            context_hash,
            ..Tape::default()
        });
    }

    pub(super) fn json_tape(&self) -> Option<&Tape<'static>> {
        self.cold_tape.as_ref().filter(|tape| tape.json)
    }
}

impl Tape<'_> {
    // The recovering parse must still finish if optional layout work runs out.
    pub(super) fn record<T>(
        &mut self,
        parse_work: &Work,
        record: impl FnOnce(&mut Self, &Work) -> Result<T, ParseError>,
    ) -> Result<Option<T>, ParseError> {
        let Some(work) = self.layout_work.take() else {
            return record(self, parse_work).map(Some);
        };
        if work.remaining_or_zero() == 0 {
            self.layout_work = Some(work);
            return Ok(None);
        }
        let result = record(self, &work);
        self.layout_work = Some(work);
        match result {
            Ok(value) => Ok(Some(value)),
            Err(ParseError::LimitExceeded { .. }) => {
                self.records = Vec::new();
                self.bases = Vec::new();
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn copy_within_budget(&self, limit: usize) -> Option<Self> {
        debug_assert!(self.prefix.is_empty() && self.prefix_bases.is_empty());
        (self.json && self.records.len() + self.bases.len() <= limit).then(|| self.clone())
    }

    pub(super) fn staged(&self) -> Option<Tape<'_>> {
        debug_assert!(self.prefix.is_empty() && self.prefix_bases.is_empty());
        self.json.then(|| Tape {
            json: true,
            prefix: &self.records,
            prefix_bases: &self.bases,
            ahead: self.ahead,
            ..Tape::default()
        })
    }

    pub(super) fn build(
        &mut self,
        parser: &super::Parser,
        end: usize,
        work: &Work,
    ) -> Result<Option<super::SyntaxTree>, ParseError> {
        self.build_with_layout(parser, end, work, false)
    }

    pub(super) fn build_with_layout(
        &mut self,
        parser: &super::Parser,
        end: usize,
        work: &Work,
        retain: bool,
    ) -> Result<Option<super::SyntaxTree>, ParseError> {
        self.record(work, |tape, work| {
            tape.build_records(parser, end, work, retain)
        })
        .map(Option::flatten)
    }

    fn build_records(
        &mut self,
        parser: &super::Parser,
        end: usize,
        work: &Work,
        retain: bool,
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
        if retain {
            crate::tree::cold::build_with_layout(
                parser,
                [self.prefix, &self.records],
                end,
                work,
                true,
            )
        } else {
            crate::tree::cold::build(parser, [self.prefix, &self.records], end, work)
        }
    }

    pub(super) fn audit_cutoff(&self) -> Option<Tape<'_>> {
        if self.ahead != 0 || self.records.len() > crate::tree::json_recovery::STAGED_RECORD_LIMIT {
            return None;
        }
        Some(Tape {
            cutoff_error: Some(false),
            ..self.staged()?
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

    pub(super) fn emit_context(&mut self, stack: &Stack, work: &Work) -> Result<(), ParseError> {
        if let Some(hash) = self.context_hash
            && self
                .records
                .last()
                .is_none_or(|record| record.size != Record::CONTEXT)
        {
            let pos = stack.reduce_pos;
            self.store(
                Record {
                    id: hash as usize,
                    start: pos,
                    end: pos,
                    size: Record::CONTEXT,
                },
                stack.pos,
                work,
            )?;
        }
        Ok(())
    }

    fn context_changed(
        &mut self,
        stack: &Stack,
        action: Candidate,
        recovery: &Recovery<'_, '_>,
        work: &Work,
    ) -> Result<(), ParseError> {
        let Some(old) = self.context_hash else {
            return Ok(());
        };
        let hash = recovery
            .parser
            .context_tracker
            .as_ref()
            .unwrap()
            .cold_hash
            .as_ref()
            .unwrap()(stack.context.as_ref().unwrap());
        if old == hash {
            return Ok(());
        }
        // Reductions emit the marker after their node. Shifts emit it
        // before the token, which action() already placed on the tape.
        let token = (matches!(action.0.kind(), ActionKind::Shift(_) | ActionKind::Skip)
            && action.1.term < recovery.parser.eof)
            .then(|| {
                self.records
                    .pop()
                    .expect("context-changing shift first stored its token")
            });
        self.emit_context(stack, work)?;
        self.context_hash = Some(hash);
        if let Some(token) = token {
            self.append(token, stack.pos, work)?;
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
                move_nodes |= !prior.is_marker();
                at -= 1;
            }
            if move_nodes {
                let moved = self.records.len() - at;
                work.spend(pos, moved)?;
                if !record.is_marker() {
                    record.size = record.size.saturating_sub(moved).max(1);
                }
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
        work: &Work,
    ) -> Result<(), ParseError> {
        let parser = recovery.parser;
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
                            start: recovery.tokens.lexical_start(pos),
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
            tape.record(self.work, |tape, work| {
                tape.action(&branch.stack, state, action, self, work)
            })?;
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
        if let Some(tape) = tape.as_deref_mut() {
            tape.record(self.work, |tape, work| {
                tape.context_changed(&branch.stack, action, self, work)
            })?;
        }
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

#[cfg(test)]
mod optional_tests {
    use std::borrow::Cow;

    use super::{Glr, GlrMode, Work};
    use crate::{Parser, SyntaxTree, external::Source};

    fn named_rows(tree: &SyntaxTree) -> Vec<(String, std::ops::Range<usize>, bool)> {
        let mut result = Vec::new();
        let mut remaining = vec![tree.root()];
        while let Some(node) = remaining.pop() {
            result.push((node.name().into(), node.range(), node.is_packed()));
            remaining.extend(node.children().rev());
        }
        result
    }

    #[test]
    fn exhausted_optional_layout_work_does_not_change_recovering_output() {
        let parser = Parser::stock_json();
        let units: Vec<u16> = "[1,2]".encode_utf16().collect();
        let expected = parser.parse_lr_utf16(&units, false).unwrap();
        let mut parse = Glr::with_source(
            &parser,
            Source::Units(Cow::Borrowed(&units)),
            GlrMode::Recovering,
        );
        parse.try_cold_recovering_layout();
        parse.cold_tape.as_mut().unwrap().layout_work = Some(Work::new(1));
        let actual = parse.drive_with_layout(true).unwrap();
        assert_eq!(named_rows(&actual), named_rows(&expected));
        let first = actual.root().children().next().unwrap();
        assert!(actual.cold_mount_lookup(&[first]).is_none());
    }

    #[test]
    fn an_actual_recovery_discards_the_optional_cold_layout() {
        let parser = Parser::stock_json();
        let units: Vec<u16> = "[1 2".encode_utf16().collect();
        let expected = parser.parse_lr_utf16(&units, false).unwrap();
        let actual = parser
            .parse_lr_utf16_retaining_cold_layout(&units, false)
            .unwrap();
        assert_eq!(named_rows(&actual), named_rows(&expected));
        let first = actual.root().children().next().unwrap();
        assert!(actual.cold_mount_lookup(&[first]).is_none());
    }
}
