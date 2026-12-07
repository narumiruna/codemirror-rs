use std::{cell::Cell, collections::VecDeque, ops::Range};

use super::{CheckpointHistory, TreeFragment};
use crate::{
    ActionKind, ParseError, Parser, SyntaxTree, Tokenizer,
    external::Source,
    parse::{Stack, Work, glr::MAX_STACK_DEPTH, reduction_base},
    tokenize::{Candidate, ReadExtent},
    tree::{Roots, TreeBuilder},
};

const OBJECT: u16 = 9;
const ARRAY: u16 = 16;
const OPEN_PAREN: u16 = 5;
const APP: u16 = 6;
const LEZER_BODY: u16 = 19;
const LEZER_PARENS: u16 = 36;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Profile {
    Json,
    Wast,
    Lezer,
}

// The large-proof floor uses parser positions: bytes or UTF-16 units.
pub(super) const MIN_SUBTREE_LEN: usize = 4096;
// A node longer than Lezer's 1024-unit buffer cap cannot be packed into a
// TreeBuffer. Shorter nodes can be standalone Trees, but are out of scope.
const UNPACKED_MIN_UNITS: usize = 1025;
const FRAGMENT_DOCUMENT_UNITS: usize = 4097;
const FRAGMENT_MARGIN_UNITS: usize = 25;

impl Profile {
    fn min_recording_len(self, buffer_length: usize) -> usize {
        match self {
            Self::Wast => buffer_length.saturating_add(1).max(2),
            Self::Json => UNPACKED_MIN_UNITS,
            Self::Lezer => MIN_SUBTREE_LEN,
        }
    }
}

fn has_units(source: &Source<'_>, range: Range<usize>, minimum: usize) -> bool {
    match source {
        Source::Bytes(bytes) => bytes.get(range).is_some_and(|slice| {
            slice.len() >= minimum
                && (slice.len() / 3 >= minimum
                    || slice.encode_utf16().take(minimum).count() == minimum)
        }),
        Source::Units(units) => units.get(range).is_some_and(|slice| slice.len() >= minimum),
        Source::Ranged(_) => false,
    }
}

const MAX_RECORDINGS: usize = 4;
// Less than the minimum LR progress budget, even at a shallower depth.
const MAX_STEPS_AT_POSITION: usize = 64;

#[derive(Clone)]
pub(super) struct Proof {
    term: u16,
    span: Range<usize>,
    read_end: usize,
    nodes: Range<usize>,
    entry_state: u16,
    exit_state: u16,
    wast_open: Option<u16>,
    peak_depth: usize,
    closing_depth: usize,
    large_reductions: usize,
    work: usize,
}

impl CheckpointHistory {
    // Cold packing can flatten deep nodes. Only retain a transition if its
    // standalone container and both delimiters survived in the published arena.
    pub(in crate::parse) fn map_packed_proofs(&mut self, tree: &SyntaxTree, work: &Work) {
        if self.proofs.is_empty() {
            return;
        }
        let cost = tree
            .node_count()
            .saturating_mul(3 + self.proofs.len().ilog2() as usize);
        if !work.try_spend(cost) {
            self.proofs.clear();
            return;
        }
        for p in &mut self.proofs {
            p.nodes = 0..0;
        }
        for id in 0..tree.node_count() {
            let n = tree.node_record(id).expect("published record");
            if !matches!(n.term(), APP | LEZER_BODY | LEZER_PARENS) || n.is_packed() {
                continue;
            }
            let span = n.range();
            let Ok(i) = self
                .proofs
                .binary_search_by_key(&span.start, |p| p.span.start)
            else {
                continue;
            };
            let proof = &mut self.proofs[i];
            if proof.span != span || proof.term != n.term() {
                continue;
            }
            let (left, right) = if proof.term == LEZER_BODY {
                ("{", "}")
            } else {
                ("(", ")")
            };
            let mut children = n.children();
            if let (Some(open), Some(close)) = (children.next(), children.next_back())
                && open.name() == left
                && open.range() == (span.start..span.start + 1)
                && close.name() == right
                && close.range() == (span.end - 1..span.end)
            {
                proof.nodes = open.record_id()..id + 1;
            }
        }
        self.proofs.retain(|p| !p.nodes.is_empty());
    }
}

impl Proof {
    fn permits(&self, state: u16, depth: usize, remaining_work: usize) -> bool {
        state == self.entry_state
            && depth + self.peak_depth < MAX_STACK_DEPTH
            && self.work <= remaining_work
    }
}

struct Recording {
    start: usize,
    term: u16,
    depth: usize,
    nodes: usize,
    roots: Roots,
    state: u16,
    work_at_start: usize,
    large_at_start: usize,
    wast_open: Option<u16>,
    peak_depth: usize,
    read_end: usize,
}

struct Shifted<'a> {
    tree: &'a SyntaxTree,
    proofs: &'a [Proof],
    old: Range<usize>,
    new_start: usize,
    allow_small: bool,
    wast_min_units: Option<usize>,
    open_edges: Option<(bool, bool)>,
}

impl<'a> Shifted<'a> {
    fn candidate(
        parser: &Parser,
        source: &Source<'_>,
        fragment: &TreeFragment<'a>,
        profile: Profile,
        allow_small: bool,
    ) -> Option<Self> {
        let min_len = if allow_small {
            profile.min_recording_len(parser.buffer_length())
        } else {
            MIN_SUBTREE_LEN
        };
        let TreeFragment {
            tree,
            old_range,
            new_range,
        } = fragment;
        if !tree.belongs_to(parser) {
            return None;
        }
        let history = tree.checkpoint_history()?;
        let old_source = history.source.as_ref()?;
        if !matches!(
            (old_source, source),
            (Source::Bytes(_), Source::Bytes(_)) | (Source::Units(_), Source::Units(_))
        ) || (profile == Profile::Json && old_range.start == new_range.start)
            || (profile == Profile::Wast
                && (!allow_small
                    || (old_range.end < old_source.len()
                        && !has_units(old_source, old_range.clone(), 128))))
            || (profile == Profile::Json
                && (old_range.start == 0
                    || new_range.start == 0
                    || old_range.end >= old_source.len()
                    || new_range.end >= source.len()))
            || old_range.end > old_source.len()
            || new_range.end > source.len()
            || old_range.len() < min_len
            || old_range.len() != new_range.len()
        {
            return None;
        }
        let first = history
            .proofs
            .partition_point(|p| p.span.start < old_range.start);
        let last = history
            .proofs
            .partition_point(|p| p.span.start < old_range.end);
        if first == last {
            return None;
        }
        Some(Self {
            tree,
            proofs: &history.proofs[first..last],
            old: old_range.clone(),
            new_start: new_range.start,
            allow_small,
            wast_min_units: (profile == Profile::Wast).then_some(min_len),
            open_edges: matches!(profile, Profile::Lezer | Profile::Wast).then_some((
                old_range.start != 0 || new_range.start != 0,
                old_range.end != old_source.len() || new_range.end != source.len(),
            )),
        })
    }

    fn unpacked_fits(&self, proof: &Proof) -> Option<()> {
        let source = self.tree.checkpoint_history()?.source.as_ref()?;
        let (gap, span) = (&self.old, &proof.span);
        // A closed document edge needs no cut. Unlike JSON, WAST proofs
        // have already passed both actual open-edge cuts in at().
        if proof.wast_open.is_some() {
            return Some(());
        }
        if span.start < gap.start
            || span.end > gap.end
            || !has_units(source, gap.start..span.start, FRAGMENT_MARGIN_UNITS)
            || !has_units(source, span.end..gap.end, FRAGMENT_MARGIN_UNITS)
            || !has_units(source, span.clone(), UNPACKED_MIN_UNITS)
        {
            return None;
        }
        // A fixed margin alone is not enough. Lezer can cut into the first
        // node inside an open edge. Require neighboring leaf records strictly
        // inside both edges. In post-order the enclosing Property can precede
        // the right leaf. Do not traverse the old tree to find a cut.
        let left = self.tree.node_record(proof.nodes.start.checked_sub(1)?)?;
        let mut right = self.tree.node_record(proof.nodes.end)?;
        if right.name() == "Property" && right.range().end == span.end {
            right = self.tree.node_record(proof.nodes.end + 1)?;
        }
        let (lo, hi) = (left.range(), right.range());
        (left.children().len() == 0
            && right.children().len() == 0
            && !lo.is_empty()
            && !hi.is_empty()
            && gap.start < lo.start
            && lo.end <= span.start
            && span.end <= hi.start
            && hi.end < gap.end)
            .then_some(())
    }

    fn open_edges_fit(&self, proof: &Proof, (left, right): (bool, bool)) -> Option<()> {
        let source = self.tree.checkpoint_history()?.source.as_ref()?;
        let span = &proof.span;
        if left {
            let neighbor = self
                .tree
                .node_record(proof.nodes.start.checked_sub(1)?)?
                .range();
            if !has_units(source, self.old.start..span.start, 25)
                || neighbor.is_empty()
                || neighbor.start <= self.old.start
                || neighbor.end > span.start
            {
                return None;
            }
        }
        if right {
            if !has_units(source, span.end..self.old.end, 25) {
                return None;
            }
            // Skip parents that closing reductions added after this subtree.
            // Decline a deep cut instead of traversing the old arena.
            let neighbor = (proof.nodes.end..)
                .take(32)
                .map_while(|id| self.tree.node_record(id))
                .map(|n| n.range())
                .find(|r| r.start >= span.end && !r.is_empty())?;
            if neighbor.end >= self.old.end {
                return None;
            }
        }
        Some(())
    }

    fn verify(self, source: &Source<'_>) -> Option<Self> {
        let old_source = self.tree.checkpoint_history()?.source.as_ref()?;
        let old = self.old.clone();
        let new = self.new_start..self.new_start + old.len();
        let same = match (old_source, source) {
            (Source::Bytes(a), Source::Bytes(b)) => a.get(old)? == b.get(new)?,
            (Source::Units(a), Source::Units(b)) => a.get(old)? == b.get(new)?,
            _ => false,
        };
        same.then_some(self)
    }

    fn at(&mut self, pos: usize) -> Option<(&'a SyntaxTree, &'a Proof, isize)> {
        let old_pos = self.old.start + pos.checked_sub(self.new_start)?;
        while let Some((proof, rest)) = self.proofs.split_first() {
            if proof.span.start > old_pos {
                return None;
            }
            self.proofs = rest;
            if proof.span.start == old_pos && proof.read_end <= self.old.end {
                if let Some(min) = self.wast_min_units {
                    let source = self.tree.checkpoint_history()?.source.as_ref()?;
                    if !has_units(source, proof.span.clone(), min) {
                        continue;
                    }
                }
                if self
                    .open_edges
                    .is_some_and(|edges| self.open_edges_fit(proof, edges).is_none())
                {
                    continue;
                }
                if proof.span.len() < MIN_SUBTREE_LEN
                    && (!self.allow_small || self.unpacked_fits(proof).is_none())
                {
                    continue;
                }
                return Some((
                    self.tree,
                    proof,
                    self.new_start as isize - self.old.start as isize,
                ));
            }
        }
        None
    }
}

pub(in super::super) struct StructuralReuse<'a> {
    profile: Profile,
    min_recording_len: usize,
    previous: VecDeque<Shifted<'a>>,
    active: Vec<Recording>,
    proofs: Vec<Proof>,
    reused: usize,
    large_reductions: usize,
}

pub(in super::super) struct Step {
    pub(in super::super) start: usize,
    pub(in super::super) depth: usize,
    pub(in super::super) steps_at_position: usize,
    pub(in super::super) action: ActionKind,
    pub(in super::super) token_term: Option<u16>,
    pub(in super::super) default_reduce: bool,
}

impl<'a> StructuralReuse<'a> {
    pub(super) fn new(
        parser: &Parser,
        source: &Source<'_>,
        fragments: &[TreeFragment<'a>],
        profile: Profile,
    ) -> Option<Self> {
        // Scans must depend only on the local state and read forward from
        // the token start. In WAST, specialization is a fixed text lookup.
        if parser.context_tracker.is_some()
            || !parser
                .tokenizers
                .iter()
                .all(|t| matches!(t, Tokenizer::Internal(_)))
        {
            return None;
        }
        let name = |term: u16| parser.names.get(usize::from(term)).map(AsRef::as_ref);
        match profile {
            Profile::Json
                if parser.specializers.is_empty()
                    && name(OBJECT) == Some("Object")
                    && name(ARRAY) == Some("Array") => {}
            Profile::Wast
                if parser.specializers.iter().all(|s| s.is_context_free())
                    && matches!(source, Source::Bytes(_) | Source::Units(_))
                    && name(OPEN_PAREN) == Some("(")
                    && name(APP) == Some("App") => {}
            Profile::Lezer
                if parser.specializers.iter().all(|s| s.is_context_free())
                    && name(LEZER_BODY) == Some("Body")
                    && name(LEZER_PARENS) == Some("ParenExpression") => {}
            _ => return None,
        }
        let document_floor = if profile == Profile::Wast {
            parser.buffer_length().saturating_mul(4).saturating_add(1)
        } else {
            FRAGMENT_DOCUMENT_UNITS
        };
        let allow_small = matches!(profile, Profile::Json | Profile::Wast)
            && !fragments.is_empty()
            && has_units(source, 0..source.len(), document_floor);
        let fragments = if profile == Profile::Lezer
            && !fragments.is_empty()
            && !has_units(source, 0..source.len(), FRAGMENT_DOCUMENT_UNITS)
        {
            &[]
        } else {
            fragments
        };
        let candidates = fragments
            .iter()
            .filter_map(|f| Shifted::candidate(parser, source, f, profile, allow_small));
        // Compare only disjoint slices in document order, even when the
        // caller supplies overlapping ranges.
        let (mut old_end, mut new_end) = (0, 0);
        let previous = candidates
            .filter_map(|gap| {
                if gap.old.start < old_end || gap.new_start < new_end {
                    return None;
                }
                old_end = gap.old.end;
                new_end = gap.new_start.checked_add(gap.old.len())?;
                gap.verify(source)
            })
            .collect();
        Some(Self {
            profile,
            min_recording_len: profile.min_recording_len(parser.buffer_length()),
            previous,
            active: Vec::new(),
            proofs: Vec::new(),
            reused: 0,
            large_reductions: 0,
        })
    }

    pub(in crate::parse) fn record_packed_graft(
        &self,
        tape: &mut Option<crate::parse::glr::OrdinaryTape>,
        work: &Work,
    ) -> Result<(), ParseError> {
        let Some(writer) = tape else { return Ok(()) };
        let p = self.proofs.last().expect("just recorded graft");
        if !matches!(self.profile, Profile::Wast | Profile::Lezer)
            || p.read_end.saturating_sub(p.span.end) > crate::tokenize::LOOKAHEAD_MARGIN
        {
            *tape = None;
            return Ok(());
        }
        writer.graft(
            crate::tree::NamedGraft {
                term: p.term,
                span: p.span.clone(),
                records: p.nodes.clone(),
            },
            work,
        )
    }

    pub(in super::super) fn may_checkpoint(&self) -> bool {
        // A prefix seed must not hide a WAST cut without a fresh graft.
        (self.profile != Profile::Wast || self.reused == 0) && self.large_reductions == 0
    }

    // The editor can force an unwind after 300 large reductions with the
    // same start. Count a conservative superset (all starts, bytes >= units)
    // and let GLR decide if an unwind is needed. Never resume a prefix that
    // has forgotten its count, and include skipped reductions at every graft.
    pub(in crate::parse) fn check_lezer_reduction(
        &mut self,
        stack: &Stack,
        action: ActionKind,
        parser: &Parser,
    ) -> Result<(), ParseError> {
        if self.profile == Profile::Lezer
            && let ActionKind::Reduce {
                depth: 1.., term, ..
            } = action
            && (usize::from(term) < parser.names.len() || term > parser.eof)
            && stack
                .reduce_pos
                .saturating_sub(stack.frames.last().expect("LR frame").start)
                >= 2000
        {
            self.charge_large(1, stack.pos)?;
        }
        Ok(())
    }

    fn charge_large(&mut self, count: usize, offset: usize) -> Result<(), ParseError> {
        self.large_reductions += count;
        if self.large_reductions > 300 {
            Err(ParseError::LimitExceeded { offset })
        } else {
            Ok(())
        }
    }

    // At a fresh position, no cache slot can hit. A proof ends with an
    // unconditional reduction after a consuming shift; no cache is live there.
    pub(in super::super) fn graft(
        &mut self,
        stack: &mut Stack,
        tree: &mut TreeBuilder,
        reads: &Cell<ReadExtent>,
        work: &Work,
        opening: Option<(&Parser, Candidate)>,
    ) -> Result<Option<usize>, ParseError> {
        // JSON can skip the first scan. WAST verifies the opening shift live.
        if (self.profile == Profile::Wast) != opening.is_some() {
            return Ok(None);
        }
        while self
            .previous
            .front()
            .is_some_and(|p| stack.pos >= p.new_start + p.old.len())
        {
            self.previous.pop_front();
        }
        let Some((old, proof, shift)) = self.previous.front_mut().and_then(|p| p.at(stack.pos))
        else {
            return Ok(None);
        };
        let depth = stack.frames.len();
        let (exit_state, idle_depth) = if let Some((parser, (action, token))) = opening {
            if !matches!(action.kind(), ActionKind::Shift(target) if proof.wast_open == Some(target))
                || token.term != OPEN_PAREN
                || token.end != stack.pos + 1
                || depth + 1 >= MAX_STACK_DEPTH
                || proof.work > work.remaining()
            {
                return Ok(None);
            }
            // The same shift starts the proven local trace. Only its final
            // goto needs an outer frame: use the actual top state, not the
            // old one. No inner frames are allocated or counted at the cut.
            let Some(exit) = parser.strict_goto(stack.state(), APP, stack.pos, work)? else {
                return Ok(None);
            };
            if proof.work > work.remaining() {
                return Ok(None);
            }
            (exit, depth + 1)
        } else {
            if proof.wast_open.is_some() || !proof.permits(stack.state(), depth, work.remaining()) {
                // Let ordinary LR enforce limits at the exact failing step.
                return Ok(None);
            }
            (proof.exit_state, depth + proof.closing_depth)
        };
        // Charge the full recorded cost, including WAST's opening scan and
        // closing goto even though we also paid for their live checks.
        work.spend(stack.pos, proof.work)
            .expect("checked work budget");
        self.charge_large(proof.large_reductions, stack.pos)?;
        let lo = stack.pos;
        let hi = proof.span.end.wrapping_add_signed(shift);
        let read_end = proof.read_end.wrapping_add_signed(shift);
        let node_start = tree.node_count();
        stack.push(exit_state, lo);
        tree.graft(&mut stack.roots, old, proof.nodes.clone(), shift);
        stack.pos = hi;
        stack.reduce_pos = hi;
        ReadExtent::observe(Some(reads), read_end, false);
        self.reused += 1;
        // Do not certify outer reductions across a jump. The actual App
        // and its proven descendants remain available for the next edit.
        self.active.clear();
        if self.profile == Profile::Wast {
            let history = old.checkpoint_history().expect("verified WAST fragment");
            let proofs = &history.proofs;
            let from = proofs.partition_point(|p| p.span.start <= proof.span.start);
            let to = proofs.partition_point(|p| p.span.start < proof.span.end);
            if work.try_spend((to - from).saturating_mul(3)) {
                self.proofs.extend(proofs[from..to].iter().filter_map(|p| {
                    if p.nodes.start < proof.nodes.start
                        || p.nodes.end > proof.nodes.end
                        || p.span.end > proof.span.end
                        || p.read_end > proof.read_end
                    {
                        return None;
                    }
                    let moved = |n| node_start + (n - proof.nodes.start);
                    Some(Proof {
                        span: p.span.start.wrapping_add_signed(shift)
                            ..p.span.end.wrapping_add_signed(shift),
                        read_end: p.read_end.wrapping_add_signed(shift),
                        nodes: moved(p.nodes.start)..moved(p.nodes.end),
                        ..p.clone()
                    })
                }));
            }
        }
        self.proofs.push(Proof {
            span: lo..hi,
            read_end,
            nodes: node_start..tree.node_count(),
            ..proof.clone()
        });
        Ok(Some(idle_depth))
    }

    pub(in super::super) fn begin_step(
        &mut self,
        source: &Source<'_>,
        stack: &Stack,
        tree: &TreeBuilder,
        work: &Work,
        fresh: bool,
        reads: &Cell<ReadExtent>,
    ) -> Option<ReadExtent> {
        let start = stack.pos;
        if fresh
            && (start != 0 || self.profile == Profile::Wast)
            && source.len() - start >= self.min_recording_len
            && (self.profile == Profile::Wast || self.active.len() < MAX_RECORDINGS)
        {
            let opening = match source {
                Source::Bytes(bytes) => u16::from(bytes.as_bytes()[start]),
                Source::Units(units) => units[start],
                Source::Ranged(_) => return None,
            };
            let term = match (self.profile, opening) {
                (Profile::Json, 0x7b) => Some(OBJECT), // '{'
                (Profile::Json, 0x5b) => Some(ARRAY),  // '['
                (Profile::Wast, 0x28) => Some(APP),    // '('
                (Profile::Lezer, 0x7b) => Some(LEZER_BODY),
                (Profile::Lezer, 0x28) => Some(LEZER_PARENS),
                _ => None,
            };
            if let Some(term) = term {
                self.active.push(Recording {
                    start,
                    term,
                    depth: stack.frames.len(),
                    nodes: tree.node_count(),
                    roots: stack.roots,
                    state: stack.state(),
                    work_at_start: work.remaining(),
                    large_at_start: self.large_reductions,
                    wast_open: None,
                    peak_depth: stack.frames.len(),
                    read_end: start,
                });
            }
        }
        (!self.active.is_empty()).then(|| reads.take())
    }

    pub(in super::super) fn finish_step(
        &mut self,
        step: Step,
        stack: &Stack,
        tree: &TreeBuilder,
        work: &Work,
        reads: &Cell<ReadExtent>,
        prior_reads: ReadExtent,
    ) {
        let observed = reads.get();
        ReadExtent::observe(Some(reads), prior_reads.end, prior_reads.eof);
        let mut keep = |r: &mut Recording| {
            r.read_end = r.read_end.max(observed.end);
            r.peak_depth = r.peak_depth.max(stack.frames.len());
            if observed.eof
                || r.peak_depth >= MAX_STACK_DEPTH
                || step.steps_at_position > MAX_STEPS_AT_POSITION
            {
                return false;
            }
            if r.start == step.start {
                // A consuming ordinary shift overwrites reduce_pos, so we
                // need not know where the preceding token ended.
                let ActionKind::Shift(target) = step.action else {
                    return false;
                };
                if self.profile == Profile::Wast {
                    if step.token_term != Some(OPEN_PAREN) {
                        return false;
                    }
                    r.wast_open = Some(target);
                }
                return stack.pos == r.start + 1 && stack.pos == stack.reduce_pos;
            }
            let ActionKind::Reduce {
                term, depth, stay, ..
            } = step.action
            else {
                return true;
            };
            if depth == 0 {
                return true;
            }
            let Some((base, _)) = reduction_base(step.depth, depth, stay) else {
                return false;
            };
            if base > r.depth {
                return true;
            }
            // The only transition allowed to read a frame from the outer
            // stack is the closing reduction's goto. It reads the verified
            // entry state, and replaces only the frames above it.
            if base == r.depth
                && !stay
                && term == r.term
                && step.default_reduce
                && step.steps_at_position == 1
                && stack.pos == stack.reduce_pos
                && stack.pos - r.start >= self.min_recording_len
                && stack.frames[base].start == r.start
                && tree.closes_subtree(stack.roots, r.roots, term, r.start..stack.pos)
            {
                self.proofs.push(Proof {
                    term,
                    span: r.start..stack.pos,
                    read_end: r.read_end.max(stack.pos),
                    nodes: r.nodes..tree.node_count(),
                    entry_state: r.state,
                    exit_state: stack.state(),
                    wast_open: r.wast_open,
                    peak_depth: r.peak_depth - r.depth,
                    closing_depth: step.depth - r.depth,
                    work: r.work_at_start - work.remaining(),
                    large_reductions: self.large_reductions - r.large_at_start,
                });
            }
            false
        };
        if self.profile == Profile::Wast {
            // App transitions nest on the LR stack. Each step updates only
            // the deepest open proof. Propagate its complete read and depth
            // extents as it closes, rather than visiting every ancestor.
            while let Some(child) = self.active.last_mut() {
                if keep(child) {
                    break;
                }
                let child = self.active.pop().expect("active App");
                if let Some(parent) = self.active.last_mut() {
                    parent.peak_depth = parent.peak_depth.max(child.peak_depth);
                    parent.read_end = parent.read_end.max(child.read_end);
                }
            }
        } else {
            self.active.retain_mut(keep);
        }
    }

    pub(in super::super) fn finish(
        mut self,
        tree: &mut TreeBuilder,
        history: &mut CheckpointHistory,
    ) {
        if !self.proofs.is_empty() {
            tree.freeze_subtrees();
            self.proofs.sort_unstable_by_key(|p| p.span.start);
        }
        history.proofs = self.proofs;
        history.reused_subtrees = self.reused;
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_STACK_DEPTH, Proof};

    #[test]
    fn rejects_mismatched_state_and_preserves_depth_and_work_limits() {
        let proof = Proof {
            term: super::LEZER_BODY,
            span: 10..5000,
            read_end: 5001,
            nodes: 2..1000,
            entry_state: 7,
            exit_state: 19,
            wast_open: None,
            peak_depth: 20,
            closing_depth: 3,
            large_reductions: 0,
            work: 10_000,
        };
        assert!(proof.permits(7, MAX_STACK_DEPTH - 21, 10_000));
        assert!(!proof.permits(6, MAX_STACK_DEPTH - 21, 10_000));
        assert!(!proof.permits(7, MAX_STACK_DEPTH - 20, 10_000));
        assert!(!proof.permits(7, MAX_STACK_DEPTH - 21, 9_999));
    }
}
