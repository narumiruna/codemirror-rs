use std::{cell::Cell, ops::Range};

use super::{CheckpointHistory, TreeFragment};
use crate::{
    ActionKind, ParseError, Parser, SyntaxTree, Tokenizer,
    external::Source,
    parse::{Frame, Stack, Work, glr::MAX_STACK_DEPTH, reduction_base},
    tokenize::{Candidate, ReadExtent},
    tree::{Roots, TreeBuilder},
};

const OBJECT: u16 = 9;
const ARRAY: u16 = 16;
const OPEN_PAREN: u16 = 5;
const APP: u16 = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Profile {
    Json,
    Wast,
}

// The existing large-proof floor is measured in parser positions: bytes
// for byte input, units for unit input. Keep it for WAST and large JSON.
pub(super) const MIN_SUBTREE_LEN: usize = 4096;
// A node longer than Lezer's 1024-unit buffer cap cannot be packed into a
// TreeBuffer. Shorter nodes can be standalone Trees, but are out of scope.
const SMALL_JSON_MIN_UNITS: usize = 1025;
const JSON_FRAGMENT_DOCUMENT_UNITS: usize = 4097;
const JSON_FRAGMENT_MARGIN_UNITS: usize = 25;

impl Profile {
    fn min_recording_len(self) -> usize {
        match self {
            Self::Json => SMALL_JSON_MIN_UNITS,
            Self::Wast => MIN_SUBTREE_LEN,
        }
    }
}

fn has_units(source: &Source<'_>, range: Range<usize>, minimum: usize) -> bool {
    match source {
        Source::Bytes(bytes) => bytes.get(range).is_some_and(|slice| {
            slice.len() >= minimum && slice.encode_utf16().take(minimum).count() == minimum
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
    span: Range<usize>,
    read_end: usize,
    nodes: Range<usize>,
    entry_state: u16,
    exit_state: u16,
    wast_open: Option<u16>,
    peak_depth: usize,
    closing_depth: usize,
    work: usize,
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
    wast_open: Option<u16>,
    peak_depth: usize,
    read_end: usize,
}

struct Shifted<'a> {
    tree: &'a SyntaxTree,
    proofs: &'a [Proof],
    old: Range<usize>,
    new_start: usize,
    allow_small_json: bool,
}

impl<'a> Shifted<'a> {
    fn candidate(
        parser: &Parser,
        source: &Source<'_>,
        fragment: &TreeFragment<'a>,
        profile: Profile,
        allow_small_json: bool,
    ) -> Option<Self> {
        let min_len = if allow_small_json {
            SMALL_JSON_MIN_UNITS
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
        ) || old_range.start == new_range.start
            || (profile == Profile::Json
                && (old_range.start == 0
                    || new_range.start == 0
                    || old_range.end >= old_source.len()
                    || new_range.end >= source.len()))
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
            allow_small_json,
        })
    }

    fn small_json_fits(&self, proof: &Proof) -> Option<()> {
        let source = self.tree.checkpoint_history()?.source.as_ref()?;
        let (gap, span) = (&self.old, &proof.span);
        if span.start < gap.start
            || span.end > gap.end
            || !has_units(source, gap.start..span.start, JSON_FRAGMENT_MARGIN_UNITS)
            || !has_units(source, span.end..gap.end, JSON_FRAGMENT_MARGIN_UNITS)
            || !has_units(source, span.clone(), SMALL_JSON_MIN_UNITS)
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
                if proof.span.len() < MIN_SUBTREE_LEN
                    && (!self.allow_small_json || self.small_json_fits(proof).is_none())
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
    previous: Option<Shifted<'a>>,
    active: Vec<Recording>,
    proofs: Vec<Proof>,
    reused: usize,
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
            _ => return None,
        }
        let allow_small_json = profile == Profile::Json
            && !fragments.is_empty()
            && has_units(source, 0..source.len(), JSON_FRAGMENT_DOCUMENT_UNITS);
        Some(Self {
            profile,
            // Compare slices only in the longest candidate. Arbitrary callers
            // can supply overlapping fragments; do not rescan every overlap.
            previous: fragments
                .iter()
                .filter_map(|f| Shifted::candidate(parser, source, f, profile, allow_small_json))
                .max_by_key(|f| f.old.len())
                .and_then(|f| f.verify(source)),
            active: Vec::new(),
            proofs: Vec::new(),
            reused: 0,
        })
    }

    pub(in super::super) fn may_checkpoint(&self) -> bool {
        // A prefix seed must not hide a WAST cut without a fresh graft.
        self.profile != Profile::Wast || self.reused == 0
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
        let Some((old, proof, shift)) = self.previous.as_mut().and_then(|p| p.at(stack.pos)) else {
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
        let lo = stack.pos;
        let hi = proof.span.end.wrapping_add_signed(shift);
        let read_end = proof.read_end.wrapping_add_signed(shift);
        let node_start = tree.node_count();
        stack.frames.push(Frame {
            state: exit_state,
            start: lo,
            output_base: stack.roots,
        });
        tree.graft(&mut stack.roots, old, proof.nodes.clone(), shift);
        stack.pos = hi;
        stack.reduce_pos = hi;
        ReadExtent::observe(Some(reads), read_end, false);
        self.reused += 1;
        // Do not build a new proof around a jump. Keep only the proof of the
        // actual shared interval, in the new coordinates, for a later edit.
        self.active.clear();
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
            && source.len() - start >= self.profile.min_recording_len()
            && self.active.len() < MAX_RECORDINGS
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
        self.active.retain_mut(|r| {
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
                && stack.pos - r.start >= self.profile.min_recording_len()
                && stack.frames[base].start == r.start
                && tree.closes_subtree(stack.roots, r.roots, term, r.start..stack.pos)
            {
                self.proofs.push(Proof {
                    span: r.start..stack.pos,
                    read_end: r.read_end.max(stack.pos),
                    nodes: r.nodes..tree.node_count(),
                    entry_state: r.state,
                    exit_state: stack.state(),
                    wast_open: r.wast_open,
                    peak_depth: r.peak_depth - r.depth,
                    closing_depth: step.depth - r.depth,
                    work: r.work_at_start - work.remaining(),
                });
            }
            false
        });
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
            span: 10..5000,
            read_end: 5001,
            nodes: 2..1000,
            entry_state: 7,
            exit_state: 19,
            wast_open: None,
            peak_depth: 20,
            closing_depth: 3,
            work: 10_000,
        };
        assert!(proof.permits(7, MAX_STACK_DEPTH - 21, 10_000));
        assert!(!proof.permits(6, MAX_STACK_DEPTH - 21, 10_000));
        assert!(!proof.permits(7, MAX_STACK_DEPTH - 20, 10_000));
        assert!(!proof.permits(7, MAX_STACK_DEPTH - 21, 9_999));
    }
}
