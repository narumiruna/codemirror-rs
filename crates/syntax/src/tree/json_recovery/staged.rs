//! Associate live ordinary closures with records copied by native staging.

use std::{ops::Range, sync::Arc};

use super::{
    Closure, MIN_GAP, MIN_LIVE_UNITS, OBJECT, Progress, Proof, ReadSource, STAGED_BUFFER_WIDTH,
    STAGED_NARROW_WIDTH, Selection, SyntaxTree, Witnesses,
    pack::{FIRST_REPEAT, Kind, Packing, Part},
};
use crate::{Parser, SyntaxNode, TreeFragment, external::Source, parse::Work};

pub(crate) struct Projection<'a> {
    claim: &'a Closure,
    source: &'a Source<'a>,
    live: [usize; 3],
    output: [Option<usize>; 3],
    ambiguous: bool,
}

impl<'a> Projection<'a> {
    pub(crate) fn new(claim: &'a Closure, source: &'a Source<'a>) -> Option<Self> {
        Some(Self {
            claim,
            source,
            live: [claim.node?, claim.open?, claim.close?],
            output: [None; 3],
            ambiguous: false,
        })
    }

    pub(in crate::tree) fn copy_record(&mut self, live: usize, output: usize) {
        for (old, new) in self.live.into_iter().zip(&mut self.output) {
            if old == live && new.replace(output).is_some() {
                self.ambiguous = true;
            }
        }
    }

    pub(crate) fn retain(
        self,
        tree: &mut SyntaxTree,
        parser: &Parser,
        work: &Work,
    ) -> Option<usize> {
        let [Some(node), Some(open), Some(close)] = self.output else {
            return None;
        };
        let (Some(config), Some(progress), Source::Units(_)) =
            (&parser.json_recovery_id, self.claim.progress, self.source)
        else {
            return None;
        };
        if self.ambiguous
            || progress.entry_depth >= progress.closing_depth
            || progress.closing_depth > progress.peak_depth
            || progress.max_steps_at_position == 0
            || progress.exit_idle == 0
            // Meter optional projection and retention only after mandatory
            // output. Lack of Work must not fail or alter the stage.
            || !work.try_spend(3 * tree.nodes.len() + 1)
        {
            return None;
        }
        let claim = Closure {
            node: Some(node),
            open: Some(open),
            close: Some(close),
            ..self.claim.clone()
        };
        let proof = tree.prove_object(self.source, &claim, STAGED_NARROW_WIDTH, work)?;
        // Freeze the staged output, never the live arena. Each proof names
        // one closed interval in the same immutable block.
        tree.nodes.freeze();
        tree.json_recovery
            .get_or_insert_with(|| {
                Box::new(Witnesses {
                    config: Arc::clone(config),
                    proofs: Vec::new(),
                    packing: None,
                    packed_source: None,
                    reused: false,
                })
            })
            .proofs
            .push(proof);
        Some(node)
    }
}

pub(crate) struct StagedSelection {
    pub(crate) selection: Selection,
    pub(crate) entry: u16,
    pub(crate) progress: Progress,
}

impl SyntaxTree {
    pub(crate) fn audit_staged_closure(
        &mut self,
        node: usize,
        span: Range<usize>,
        layout: &Packing,
        work: &Work,
    ) -> Option<()> {
        let i = self
            .json_recovery
            .as_ref()?
            .proofs
            .iter()
            .position(|p| p.node == node && p.span == span)?;
        // Direct lookup cannot enter a buffer. Match every named descendant
        // against the native winner, not just the outer span on the tape.
        let target = layout.direct_at(span.start, &layout.root.span, work)?;
        if target.term() != Some(OBJECT) || target.span != span {
            return None;
        }
        let mut actual = vec![SyntaxNode {
            tree: self,
            id: node,
        }];
        if !match_records(target, &mut actual, work) || !actual.is_empty() {
            return None;
        }
        self.json_recovery.as_mut()?.proofs[i].staged_standalone = true;
        Some(())
    }

    pub(crate) fn attach_staged_layout(&mut self, layout: Packing) {
        if let Some(w) = &mut self.json_recovery
            && w.proofs.iter().any(|p| p.staged_standalone)
        {
            w.packing = Some(layout);
        }
    }

    /// Whether a native staged tree has an audited standalone JSON Object.
    #[doc(hidden)]
    pub fn has_staged_json_fragment(&self) -> bool {
        self.json_recovery.as_ref().is_some_and(|w| {
            w.packing.is_some() && w.proofs.iter().any(|proof| proof.staged_standalone)
        })
    }

    pub(in crate::tree) fn discard_staged_json_closure(&mut self) {
        if self
            .json_recovery
            .as_ref()
            .is_some_and(|w| w.proofs.iter().any(|proof| proof.progress.is_some()))
        {
            // Assert unique ownership before discarding the proofs. Warm
            // output can still share records from this staged block.
            self.nodes.restore_tail();
            self.json_recovery = None;
        }
    }
}

fn match_records(part: &Part, actual: &mut Vec<SyntaxNode<'_>>, work: &Work) -> bool {
    if !work.try_spend(1 + part.children.len()) {
        return false;
    }
    if let Some(term) = part.term().filter(|&term| term < FIRST_REPEAT) {
        let Some(node) = actual.pop() else {
            return false;
        };
        if node.term() != term
            || node.range() != part.span
            || !work.try_spend(node.children().len() + 1)
        {
            return false;
        }
        let mut children: Vec<_> = node.children().rev().collect();
        part.children
            .iter()
            .all(|child| match_records(child, &mut children, work))
            && children.is_empty()
    } else {
        part.children
            .iter()
            .all(|child| match_records(child, actual, work))
    }
}

pub(crate) fn select_staged_json(
    fragment: &TreeFragment<'_>,
    parser: &Parser,
    strict: bool,
    after: &Source<'_>,
    cutoff: usize,
    work: &Work,
) -> Option<(StagedSelection, Option<StagedSelection>)> {
    let old = fragment.tree;
    let w = old.json_recovery.as_ref()?;
    let pack = w.packing.as_ref()?;
    let (from, to) = (&fragment.old_range, &fragment.new_range);
    if !work.try_spend(1)
        || !old.belongs_to(parser)
        || !Arc::ptr_eq(&w.config, parser.json_recovery_id.as_ref()?)
        || !matches!(after, Source::Units(_))
        || after.len() < MIN_LIVE_UNITS
        // The preceding edit must be near the start. The short leading
        // fragment cannot offer a standalone candidate before this gap.
        || !(1..MIN_GAP).contains(&from.start)
        || !(1..MIN_GAP).contains(&to.start)
        || old.root().range() != (0..from.end)
        || to.end >= after.len()
        || from.len() != to.len()
        || from.len() < MIN_GAP
    {
        return None;
    }
    let map = |pos: usize| to.start + (pos - from.start);
    let eligible = |p: &&Proof| {
        p.staged_standalone
            && p.progress.is_some_and(|progress| progress.strict == strict)
            && from.start <= p.span.start
            && p.read_end <= from.end
    };
    let proof = w
        .proofs
        .iter()
        .filter(eligible)
        .find(|p| map(p.span.start) == cutoff)?;
    let safe = pack.open_window(from.clone(), work)?;
    let select = |proof: &Proof| {
        let target = pack.direct_at(proof.span.start, &safe, work)?;
        let start = map(proof.span.start);
        let read_end = map(proof.read_end);
        if target.term() != Some(OBJECT)
            || target.span != proof.span
            || proof.read_end > safe.end
            || !work.try_spend(proof.read_end - proof.span.start)
            || !proof.source.matches(after, start..read_end)
        {
            return None;
        }
        Some(StagedSelection {
            entry: proof.entry,
            progress: proof.progress?,
            selection: Selection {
                node: proof.node,
                span: start..map(proof.span.end),
                read_end,
                exit: proof.exit,
                records: proof.records.clone()?,
                shift: isize::try_from(to.start)
                    .ok()?
                    .checked_sub(isize::try_from(from.start).ok()?)?,
                work: proof.work,
            },
        })
    };
    if no_earlier_tree(&pack.root, &safe, proof.span.start, None, work) {
        return Some((select(proof)?, None));
    }
    // Do not omit an earlier candidate. A later wide claim may use the
    // narrow claim only if it is itself the first candidate in the gap and
    // no other Tree could be selected before the later opening.
    if proof.span.len() <= STAGED_BUFFER_WIDTH {
        return None;
    }
    let earlier = w
        .proofs
        .iter()
        .filter(eligible)
        .find(|p| p.span.len() == STAGED_NARROW_WIDTH && p.read_end <= proof.span.start)?;
    if !no_earlier_tree(&pack.root, &safe, earlier.span.start, None, work)
        || !no_earlier_tree(
            &pack.root,
            &safe,
            proof.span.start,
            Some(&earlier.span),
            work,
        )
    {
        return None;
    }
    Some((select(proof)?, Some(select(earlier)?)))
}

// FragmentCursor cannot enter buffers. Decline any earlier standalone Tree
// including a repeat that it could remember and reuse. After one verified
// reuse the cursor passes that entire Object, including its descendants.
fn no_earlier_tree(
    parent: &Part,
    safe: &Range<usize>,
    start: usize,
    reused: Option<&Range<usize>>,
    work: &Work,
) -> bool {
    for child in &parent.children {
        if !work.try_spend(1) {
            return false;
        }
        if child.span.start >= start {
            break;
        }
        if child.kind != Kind::Buffer
            && child.span.end >= safe.start
            && !(reused == Some(&child.span) && child.term() == Some(OBJECT))
            && ((child.span.start >= safe.start && child.span.end <= safe.end)
                || !no_earlier_tree(child, safe, start, reused, work))
        {
            return false;
        }
    }
    true
}

impl SyntaxNode<'_> {
    /// Check this record's staged ordinary JSON closure against exact input
    /// units at a mapped Object start. This checks only the saved read range
    /// and parser identity, not open fragment edges or the live LR state.
    #[doc(hidden)]
    pub fn matches_staged_json_closure(
        self,
        parser: &Parser,
        strict: bool,
        input: &[u16],
        mapped_start: usize,
    ) -> bool {
        let Some(witnesses) = &self.tree.json_recovery else {
            return false;
        };
        let Some(proof) = witnesses.proofs.iter().find(|proof| proof.node == self.id) else {
            return false;
        };
        let ReadSource::Units(units) = &proof.source else {
            return false;
        };
        self.tree.belongs_to(parser)
            && parser
                .json_recovery_id
                .as_ref()
                .is_some_and(|id| Arc::ptr_eq(id, &witnesses.config))
            && proof
                .progress
                .is_some_and(|progress| progress.strict == strict)
            && mapped_start
                .checked_add(units.len())
                .and_then(|end| input.get(mapped_start..end))
                == Some(units.as_ref())
    }
}
