//! Record actual LR actions for cold tree construction. An ordinary parse
//! writes one tape. Supported GLR forks share history until a winner is known.

use super::{
    ActionKind, Candidate, Glr, GlrMode, ParseError, Recovery, Stack, State, Work, reduction_base,
};
use crate::{external::Source, tokenize::LOOKAHEAD_MARGIN, tree::cold::Record};

mod history;

const MAX_OPTIONAL_LAYOUT_WORK: usize = 1 << 20;

#[derive(Clone, Default)]
pub(super) struct Tape<'a> {
    json: bool,
    pub(super) wast_capture: bool,
    pub(super) wast_old: Option<std::sync::Arc<crate::tree::cold::wast::Sources>>,
    wast_stage: bool,
    wast_structural: bool,
    closed_winner: bool,
    history: Option<history::History>,
    local_base: usize,
    // An ordinary cutoff closure borrows a prefix. Its reductions run at the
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

/// Emit the same ordinary records on deterministic LR as on a single GLR branch.
#[derive(Default)]
pub(in crate::parse) struct OrdinaryTape {
    tape: Tape<'static>,
    grafts: Vec<crate::tree::NamedGraft>,
}

impl OrdinaryTape {
    pub(in crate::parse) fn new(optional: bool, work: &Work) -> Self {
        let mut out = Self::default();
        if optional {
            out.tape.layout_work = Some(Work::new(work.remaining().min(MAX_OPTIONAL_LAYOUT_WORK)));
        }
        out
    }

    pub(in crate::parse) fn observe(
        &mut self,
        end: usize,
        pos: usize,
        work: &Work,
    ) -> Result<(), ParseError> {
        self.tape
            .record(work, |t, w| t.observe(end, pos, w))
            .map(|_| ())
    }

    pub(in crate::parse) fn action(
        &mut self,
        stack: &Stack,
        state: State,
        candidate: Candidate,
        parser: &crate::Parser,
        tokens: &crate::tokenize::TokenCache<'_>,
        work: &Work,
    ) -> Result<(), ParseError> {
        self.tape
            .record(work, |t, w| {
                history::Step::ordinary(stack, state, candidate, parser, tokens)?.apply(t, w)
            })
            .map(|_| ())
    }

    pub(in crate::parse) fn graft(
        &mut self,
        graft: crate::tree::NamedGraft,
        work: &Work,
    ) -> Result<(), ParseError> {
        self.tape
            .reuse_container(graft.span.clone(), usize::from(graft.term), work)?;
        work.push(graft.span.start, &mut self.grafts, graft)
    }

    pub(in crate::parse) fn finish(
        mut self,
        parser: &crate::Parser,
        end: usize,
        tokens: &crate::tokenize::TokenCache<'_>,
        source: &crate::tree::TreeBuilder,
        work: &Work,
        sql_layout: bool,
    ) -> Result<Option<crate::SyntaxTree>, ParseError> {
        self.tape.wast_capture = !sql_layout && self.grafts.is_empty() && parser.is_wast_physical();
        self.tape.wast_structural = self.tape.wast_capture;
        Ok(self
            .tape
            .build_for_input(parser, end, tokens, work, sql_layout)?
            .and_then(|tree| tree.restore_named_grafts(source, &self.grafts, work)))
    }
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

    pub(super) fn supports_cold_lr(&self) -> bool {
        // Only use deterministic token hooks. Strict trackers must supply
        // the hash from the pinned grammar to place context markers.
        self.parser.context_tracker.as_ref().is_none_or(|tracker| {
            tracker.deterministic
                && (tracker.token_cache_ignores_context || tracker.cold_hash.is_some() || self.parser.stock_go_context())
        }) && self.parser.tokenizers.iter().all(|tokenizer| {
            !matches!(tokenizer, crate::Tokenizer::External(hook) if !hook.deterministic)
        })
    }

    // Recovery discards speculative action histories, not the winner's roots.
    // Build in exact units, including the ordinary byte-to-unit projection.
    pub(super) fn packed_recovery_winner(
        &self,
        roots: super::Roots,
        end: usize,
        retain: bool,
    ) -> Option<super::SyntaxTree> {
        if !(self.mode == GlrMode::Recovering
            || self.mode == GlrMode::WastRecovering && self.tree.physical_lookahead.is_some()
            || self.tracks_json_objects())
            || !(self.parser.packed_unit_output
                || retain
                    && (self.parser.prune_recovery_frontier
                        || self.parser.context_tracker.is_some()))
            || end != self.tokens.input_source().len()
            || !self.supports_cold_lr()
            || !self.parser.context_tracker.as_ref().is_none_or(|t| {
                t.token_cache_ignores_context
                    || self.parser.stock_go_context()
                    || self.parser.tracks_indent_fragments() && self.tree.indent.is_some()
            })
        {
            return None;
        }
        // Keep the short-layout allowance for small inputs. Larger winners
        // use the existing cold layout budget, bounded by the parse budget.
        // A refused projection leaves enough work for the native output.
        let limit = if end <= crate::tree::cold::BUFFER {
            1 << 16
        } else {
            MAX_OPTIONAL_LAYOUT_WORK
        };
        // Go publishes packed nodes for raw input as well as fragment donors.
        // Its reachable record count scales with the input. Meter the entire
        // attempt and reserve half the remaining work for the named fallback.
        let go_output = self.parser.stock_go_context() && self.parser.packed_unit_output;
        let cap = if go_output {
            self.work.remaining() / 2
        } else {
            self.work.remaining().min(limit)
        };
        let trial = Work::new(cap);
        let tree = self
            .tree
            .winner_records(roots, end, &trial)
            .ok()
            .flatten()
            .and_then(|records| {
                let mut tape = Tape {
                    context_hash: self
                        .tree
                        .indent
                        .as_ref()
                        .and_then(|i| i.close)
                        .map(|(_, hash)| hash),
                    wast_capture: self.tree.physical_lookahead.is_some(),
                    wast_old: self.wast_cursor.as_ref().map(|cursor| cursor.cache.clone()),
                    records,
                    ..Default::default()
                };
                tape.build_for_input(self.parser, end, &self.tokens, &trial, retain)
                    .ok()
                    .flatten()
            });
        if go_output || tree.is_some() && self.parser.packed_unit_output {
            self.work.spend(end, cap - trial.remaining_or_zero()).ok()?;
        }
        tree
    }

    pub(super) fn enable_byte_job_tape(&mut self) {
        if self.parser.packed_unit_output
            && matches!(self.tokens.input_source(), Source::Bytes(_))
            && self.supports_cold_lr()
        {
            // Keep byte progress and input dependencies. Only packing uses units.
            self.enable_cold_tape(false);
        }
    }

    pub(super) fn enable_cold_strict_lr(&mut self) {
        if self.supports_cold_lr() {
            self.enable_cold_strict_units();
        }
    }

    pub(super) fn enable_retained_layout(&mut self) {
        if self.mode == GlrMode::Recovering && !self.parser.packed_unit_output {
            self.try_cold_recovering_layout();
        } else {
            self.enable_cold_strict_lr();
        }
    }

    pub(super) fn enable_sql_bytes(&mut self) {
        self.enable_cold_tape(false);
        self.cold_tape.as_mut().unwrap().layout_work = Some(Work::new(
            self.work.remaining().min(MAX_OPTIONAL_LAYOUT_WORK),
        ));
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
        if (self.mode == GlrMode::EditorStrict
            || (matches!(self.mode, GlrMode::Recovering | GlrMode::WastRecovering)
                && self.parser.packed_unit_output))
            && matches!(
                self.tokens.input_source(),
                Source::Units(_) | Source::Ranged(_)
            )
        {
            self.enable_cold_tape(false);
            if self.mode == GlrMode::Recovering
                && (self.parser.forward_unit_fragments || self.parser.stock_go_context())
            {
                // A repair can discard the action tape. Keep lookahead markers
                // on each branch so the winning records still prove packing.
                self.track_physical_history();
            }
        }
    }

    pub(super) fn enable_cold_tape(&mut self, json: bool) {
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
    // Ordinary action history is gone after a repair. Use only records
    // reachable from the chosen private closure. Keep work for the named
    // stage if physical records are incomplete or the trial exceeds its cap.
    pub(super) fn staged_winner_sources(cursor: Option<&crate::tree::cold::wast::Cursor>) -> Self {
        Self {
            wast_old: cursor.map(|c| c.cache.clone()),
            wast_stage: true,
            ..Self::default()
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn pack_staged_winner(
        mut self,
        parser: &crate::Parser,
        tree: &crate::tree::TreeBuilder,
        roots: super::Roots,
        end: usize,
        live_deferred: &[crate::tree::DeferredChildren],
        tokens: &super::TokenCache<'_>,
        work: &Work,
        sql: bool,
    ) -> Result<Option<crate::SyntaxTree>, ParseError> {
        let reserved = work.remaining() / 2;
        let cap = if parser.stock_go_context() && parser.packed_unit_output {
            reserved
        } else {
            reserved.min(MAX_OPTIONAL_LAYOUT_WORK)
        };
        let trial = Work::new(cap);
        let output = tree
            .staged_winner_records(roots, end, &trial, live_deferred)
            .ok()
            .flatten()
            .and_then(|records| {
                self.records = records;
                self.closed_winner = true;
                self.context_hash = tree
                    .indent
                    .as_ref()
                    .and_then(|i| i.close)
                    .map(|(_, hash)| hash);
                self.wast_capture = tree.physical_lookahead.is_some();
                self.build_for_input(parser, end, tokens, &trial, sql)
                    .ok()
                    .flatten()
            });
        work.spend(end, cap - trial.remaining_or_zero())?;
        Ok(output)
    }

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

    pub(super) fn copy_within_budget(&self, limit: usize, packed: bool) -> Option<Self> {
        debug_assert!(self.prefix.is_empty() && self.prefix_bases.is_empty());
        ((self.json || packed)
            && self.history.is_none()
            && self.layout_work.is_none()
            && self.records.len() + self.bases.len() <= limit)
            .then(|| self.clone())
    }

    pub(super) fn staged(&self) -> Option<Tape<'_>> {
        debug_assert!(self.prefix.is_empty() && self.prefix_bases.is_empty());
        self.json.then(|| self.borrow_prefix())
    }

    fn borrow_prefix(&self) -> Tape<'_> {
        Tape {
            json: self.json,
            wast_capture: self.wast_capture,
            wast_old: self.wast_old.clone(),
            wast_stage: true,
            prefix: &self.records,
            prefix_bases: &self.bases,
            local_base: self.local_base,
            ahead: self.ahead,
            ..Tape::default()
        }
    }

    /// Borrow the completed ordinary records for a template's numeric-side
    /// mount lookup. Do not publish a refused tape, or spend the live tape's
    /// optional layout quota on a speculative cutoff.
    pub(super) fn staged_template(&self) -> Option<Tape<'_>> {
        let budget = self.layout_work.as_ref()?;
        (self.history.is_none() && self.context_hash.is_none() && budget.remaining_or_zero() > 0)
            .then(|| Tape {
                layout_work: Some(budget.clone()),
                ..self.borrow_prefix()
            })
    }

    pub(super) fn staged_lr(&self, shift_only: bool) -> Option<Tape<'_>> {
        // A forced reduction ends at the cutoff. It cannot sink a node into
        // the borrowed prefix. Strict context markers need their own replay.
        (self.history.is_none()
            && (shift_only || self.context_hash.is_none())
            && self.layout_work.is_none())
        .then(|| Tape {
            context_hash: self.context_hash,
            ..self.borrow_prefix()
        })
    }

    pub(super) fn build_for_input(
        &mut self,
        parser: &super::Parser,
        end: usize,
        tokens: &super::TokenCache<'_>,
        work: &Work,
        retain: bool,
    ) -> Result<Option<super::SyntaxTree>, ParseError> {
        if self.wast_capture
            // A short donor can become eligible after an insertion. The
            // fragment cursor tests the new input length, not the donor length.
            && (!self.wast_structural || tokens.input_source().len() > parser.buffer_length().saturating_mul(4))
            && let Some(mut input) = crate::tree::cold::wast::UnitView::new(tokens.input_source())
        {
            if parser.tracks_shift_context() {
                // A reconstructed winner without its action history cannot
                // establish the indentation hash of every physical Tree.
                if self.context_hash.is_none() {
                    return Ok(None);
                }
                if self.wast_stage && !self.closed_winner {
                    self.emit_context(end, end, work)?;
                }
            }
            self.close(end, work)?;
            input.node_types = tokens.physical_node_types.as_ref();
            return crate::tree::cold::wast::build(
                parser,
                [self.prefix, &self.records],
                end,
                work,
                input,
                self.wast_old.as_deref(),
                if self.wast_stage {
                    crate::tree::cold::wast::Publication::Prefix
                } else if self.wast_structural {
                    crate::tree::cold::wast::Publication::Structural
                } else {
                    crate::tree::cold::wast::Publication::Complete
                },
            );
        }
        if !tokens.needs_byte_projection() {
            return self.build_with_layout(parser, end, work, retain);
        }
        self.record(work, |t, w| {
            t.build_projected_bytes(parser, end, tokens, w, retain)
        })
        .map(Option::flatten)
    }

    fn build_projected_bytes(
        &mut self,
        parser: &super::Parser,
        end: usize,
        tokens: &super::TokenCache<'_>,
        work: &Work,
        retain: bool,
    ) -> Result<Option<super::SyntaxTree>, ParseError> {
        // Stack positions and tape ranges on a byte job use original bytes.
        // Pack in units so the 1024-unit and 16-bit boundaries match Lezer.
        // Lookahead IDs already count units. Do not alter the borrowed prefix.
        debug_assert!(!self.json && self.layout_work.is_none());
        self.close(end, work)?;
        let units = tokens.utf16_offset(end);
        let lookup = tokens.input_source().len().ilog2() as usize + 2;
        let Source::Bytes(bytes) = tokens.input_source() else {
            unreachable!("byte projection")
        };
        let binary_cost = self.len().saturating_mul(1 + 2 * lookup);
        // A dense tape can revisit endpoints thousands of times, in reduce
        // order rather than byte order. Index all boundaries once when that
        // costs less than two binary searches per record.
        let dense_cost = bytes
            .len()
            .saturating_mul(2)
            .saturating_add(self.len().saturating_mul(3));
        work.spend(end, binary_cost.min(dense_cost).saturating_add(1))?;
        let dense = (dense_cost < binary_cost).then(|| {
            let mut map = Vec::with_capacity(bytes.len() + 1);
            map.push(0);
            let mut units = 0;
            for ch in bytes.chars() {
                units += ch.len_utf16();
                map.extend(std::iter::repeat_n(units, ch.len_utf8()));
            }
            map
        });
        let at = |byte| {
            dense
                .as_ref()
                .map_or_else(|| tokens.utf16_offset(byte), |map| map[byte])
        };
        let mut records = Vec::with_capacity(self.len());
        records.extend(
            self.prefix
                .iter()
                .chain(&self.records)
                .map(|record| Record {
                    start: at(record.start),
                    end: at(record.end),
                    // SQL dependencies in a retained byte cache use bytes,
                    // unlike ordinary lookahead records, which count units.
                    id: if record.sql_size().is_some() {
                        let read = record.end.saturating_add(record.id / 64);
                        let limit = at(read.min(bytes.len())) + read.saturating_sub(bytes.len());
                        (limit - at(record.end)) * 64 + record.id % 64
                    } else {
                        record.id
                    },
                    ..*record
                }),
        );
        let mut tree =
            crate::tree::cold::build_with_layout(parser, [&[], &records], units, work, retain)
                .map_err(|error| error.map_offset(|_| end))?;
        if let Some(tree) = &mut tree {
            work.spend(end, 2 * tree.node_count())?;
            if retain {
                tree.project_sql_bytes(bytes, work)?;
            } else {
                tree.project_glr_ranges(|at| tokens.byte_offset(at));
            }
        }
        Ok(tree)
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

    pub(super) fn forced_error(
        &mut self,
        pos: usize,
        fresh: bool,
        work: &Work,
    ) -> Result<bool, ParseError> {
        if self.json {
            return Ok(fresh && self.cutoff_error(pos, work)?);
        }
        // Lezer suppresses a second empty error only when the previous error
        // is in the current frame. Use tape indices (including repeat nodes),
        // not the native tree's count of named children.
        work.spend(pos, 1)?;
        let base = self.bases.last().or(self.prefix_bases.last()).copied();
        let previous = self.local_last();
        if base.is_none_or(|base| base < self.len())
            && previous.is_some_and(|r| r.id == 0 && !r.is_marker())
        {
            return Ok(true);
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
        Ok(true)
    }

    pub(super) fn recorded_cutoff_error(&self) -> bool {
        self.cutoff_error == Some(true)
    }

    pub(super) fn audit_records(&self) -> [&[Record]; 2] {
        [self.prefix, &self.records]
    }

    /// The parser pushed one frame. The receipt may retain several anonymous
    /// group boundaries, but it never contains the rows of a reused buffer.
    pub(super) fn sql_group(
        &mut self,
        start: usize,
        packet: &[Record],
        work: &Work,
    ) -> Result<(), ParseError> {
        self.push_base(start, work)?;
        for &r in packet {
            self.append(r, r.end, work)?;
        }
        Ok(())
    }

    pub(super) fn reuse_container(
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

    pub(super) fn last_end(&self) -> Option<usize> {
        self.local_last().map(|r| r.end)
    }

    fn local_last(&self) -> Option<&Record> {
        (self.len() > self.local_base)
            .then(|| self.records.last().or(self.prefix.last()))
            .flatten()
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
        if self.local_last().is_none_or(|record| record.size != 0) {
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

    fn emit_context(&mut self, cursor: usize, pos: usize, work: &Work) -> Result<(), ParseError> {
        if let Some(hash) = self.context_hash
            && self
                .local_last()
                .is_none_or(|record| record.size != Record::CONTEXT)
        {
            self.store(
                Record {
                    id: hash as usize,
                    start: pos,
                    end: pos,
                    size: Record::CONTEXT,
                },
                cursor,
                work,
            )?;
        }
        Ok(())
    }

    pub(super) fn change_hash(
        &mut self,
        pos: usize,
        reduce_pos: usize,
        hash: i64,
        after_token: bool,
        work: &Work,
    ) -> Result<(), ParseError> {
        // Reductions emit the marker after their node. Shifts emit it
        // before the token, which action() already placed on the tape.
        let token = after_token.then(|| {
            self.records
                .pop()
                .expect("context-changing shift first stored its token")
        });
        self.emit_context(pos, reduce_pos, work)?;
        self.context_hash = Some(hash);
        if let Some(token) = token {
            self.append(token, pos, work)?;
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
            while at > self.local_base {
                work.spend(pos, 1)?;
                let prior = self.records[at - 1];
                if prior.end <= record.end {
                    break;
                }
                move_nodes |= !prior.is_marker();
                // Never sink a reduction into the interior of a reused Tree.
                at -= prior.sql_size().unwrap_or(1);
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
        action: Candidate,
        recovery: &Recovery<'_, '_>,
        work: &Work,
    ) -> Result<(), ParseError> {
        debug_assert_eq!(
            self.prefix_bases.len() + self.bases.len() + 1,
            stack.frames.len()
        );
        history::Step::action(stack, state, action, recovery)?.apply(self, work)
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
                tape.action_on_head(branch, state, action, self, work)
            })?;
            if let Some(capture) = &mut capture {
                capture.cold_tape_work += before - self.work.remaining();
            }
        }
        let prior = capture
            .as_deref()
            .filter(|c| c.is_staged())
            .map(|c| c.closures.len());
        let tracker = self
            .parser
            .context_tracker
            .as_ref()
            .and_then(|tracker| tracker.cold_hash.as_deref());
        let prior_hash = tape.as_deref().and_then(|tape| {
            let hash = tape.context_hash?;
            if tape.has_history() {
                Some(tracker?(branch.stack.context.as_ref()?))
            } else {
                Some(hash)
            }
        });
        self.apply_ordinary(capture.as_deref_mut(), branch, state, action, work_before)?;
        if let (Some(tape), Some(before), Some(hash)) = (tape.as_deref_mut(), prior_hash, tracker) {
            let stack = &mut branch.stack;
            let after = hash(stack.context.as_ref().expect("tracked stack"));
            if before != after {
                let after_token =
                    matches!(action.0.kind(), ActionKind::Shift(_) | ActionKind::Skip)
                        && action.1.term < self.parser.eof;
                tape.record(self.work, |tape, work| {
                    tape.context_on_head(
                        &mut stack.tape_head,
                        stack.pos,
                        stack.reduce_pos,
                        after,
                        after_token,
                        work,
                    )
                })?;
            }
        }
        if let (Some(capture), Some(prior)) = (capture, prior)
            && let Some(closure) = capture.closures.get(prior)
        {
            let marker = tape.as_deref().and_then(|tape| {
                let record = tape.records.last()?;
                (record.id == usize::from(closure.progress?.term)
                    && (record.start..record.end) == closure.span)
                    .then_some(tape.records.len() - 1)
            });
            capture.tape_objects.push(marker);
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
