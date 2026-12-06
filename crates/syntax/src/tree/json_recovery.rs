//! Source, closure, and restricted packing evidence for a winning JSON Object.

use std::{fmt, ops::Range, sync::Arc};

use super::{Node, Roots, SyntaxTree, TreeBuilder};
use crate::{Parser, external::Source, parse::Work};

mod pack;
mod select;
mod staged;
mod staged_pack;
pub(crate) use select::{MIN_GAP, Selection};
pub(crate) use staged::{Projection, StagedSelection, select_staged_json};
pub(crate) use staged_pack::{STAGED_RECORD_LIMIT, layout as staged_layout};
#[cfg(test)]
mod tests;

use super::cold::BUFFER;
pub(crate) use pack::PACK_WORK;
use pack::Packing;

pub(crate) const OPEN: u16 = 8;
pub(crate) const CLOSE: u16 = 7;
pub(crate) const OBJECT: u16 = 9;
// Minimum captured width in UTF-16 units, from the pinned direct-1009 case.
pub(crate) const MIN_WIDTH: usize = 1009;
pub(crate) const MIN_WIDTH_WITHOUT_LAYOUT: usize = BUFFER + 1;
// The legacy staged slot accepts the buffer limit or wider. A separate
// trial slot admits the next width without displacing the legacy claim.
pub(crate) const STAGED_BUFFER_WIDTH: usize = BUFFER;
pub(crate) const STAGED_NARROW_WIDTH: usize = BUFFER - 1;
// The other bounds count native offsets and named records.
pub(crate) const MAX_READ: usize = 8192;
// The pinned parser looks for fragments above four buffer widths.
pub(crate) const MIN_LIVE_UNITS: usize = BUFFER * 4 + 1;
const MAX_NODES: usize = 1024;

#[derive(Clone)]
pub(crate) struct Closure {
    pub(crate) node: Option<usize>,
    pub(crate) open: Option<usize>,
    pub(crate) close: Option<usize>,
    pub(crate) span: Range<usize>,
    pub(crate) read_end: usize,
    pub(crate) entry: u16,
    pub(crate) exit: u16,
    pub(crate) work: usize,
    pub(crate) progress: Option<Progress>,
}

/// Ordinary progress from the first step at '{' through the first step
/// after '}'. Depths count the initial frame. The opening shift costs one
/// step of the incoming idle budget. Later shifts reset it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Progress {
    pub(crate) strict: bool,
    pub(crate) entry_depth: usize,
    pub(crate) peak_depth: usize,
    pub(crate) closing_depth: usize,
    pub(crate) max_steps_at_position: usize,
    pub(crate) exit_idle: usize,
}

impl Closure {
    pub(super) fn remap(&mut self, ids: &[usize], work: &Work) {
        if !work.try_spend(3) {
            self.node = None;
            return;
        }
        let new_id = |id: usize| (ids[id] != usize::MAX).then_some(ids[id]);
        self.node = self.node.and_then(new_id);
        self.open = self.open.and_then(new_id);
        self.close = self.close.and_then(new_id);
    }
}

pub(super) struct Witnesses {
    config: Arc<()>,
    proofs: Vec<Proof>,
    packing: Option<Packing>,
    // The bounded packing projection describes the complete old input.
    packed_source: Option<ReadSource>,
    reused: bool,
}

struct Proof {
    node: usize,
    span: Range<usize>,
    read_end: usize,
    entry: u16,
    exit: u16,
    work: usize,
    progress: Option<Progress>,
    records: Option<Range<usize>>,
    staged_standalone: bool,
    // This dependency ends at the observed exclusive right read, not at '}'.
    source: ReadSource,
}

enum ReadSource {
    Bytes(Box<str>),
    Units(Box<[u16]>),
}

impl ReadSource {
    fn copy(source: &Source<'_>, range: Range<usize>) -> Option<Self> {
        match source {
            Source::Bytes(text) => Some(Self::Bytes(text.get(range)?.into())),
            Source::Units(units) => Some(Self::Units(units.get(range)?.into())),
            Source::Ranged(_) => None,
        }
    }

    fn matches(&self, source: &Source<'_>, range: Range<usize>) -> bool {
        match (self, source) {
            (Self::Bytes(a), Source::Bytes(b)) => b.get(range) == Some(a.as_ref()),
            (Self::Units(a), Source::Units(b)) => b.get(range) == Some(a.as_ref()),
            _ => false,
        }
    }
}

// The packing allowance bounds the whole-source scan and offset map. The
// initial length charge also bounds the size of the exact snapshot we retain.
// Do not normalize CR or map byte positions inside a scalar.
struct UnitOffsets {
    len: usize,
    byte_to_unit: Option<Vec<usize>>,
}

impl UnitOffsets {
    fn new(source: &Source<'_>, work: &Work) -> Option<Self> {
        if !work.try_spend(source.len()) {
            return None;
        }
        let mut result = Self {
            len: source.len(),
            byte_to_unit: None,
        };
        match source {
            Source::Bytes(text) if !text.as_bytes().contains(&b'\r') => {
                if !work.try_spend(text.len()) {
                    return None;
                }
                if !text.is_ascii() {
                    if !work.try_spend(2 * text.len() + 1) {
                        return None;
                    }
                    let mut map = vec![usize::MAX; text.len() + 1];
                    let mut units = 0;
                    for (at, ch) in text.char_indices() {
                        map[at] = units;
                        units += ch.len_utf16();
                    }
                    map[text.len()] = units;
                    result.len = units;
                    result.byte_to_unit = Some(map);
                }
            }
            Source::Units(units) if !units.contains(&u16::from(b'\r')) => {}
            _ => return None,
        }
        Some(result)
    }

    fn at(&self, native: usize) -> Option<usize> {
        match &self.byte_to_unit {
            Some(map) => map.get(native).copied().filter(|&at| at != usize::MAX),
            None => (native <= self.len).then_some(native),
        }
    }
}

impl fmt::Debug for Witnesses {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JsonRecovery")
            .field("config", &self.config)
            .field("proofs", &self.proofs)
            .field("packed", &self.packing.is_some())
            .finish()
    }
}

impl fmt::Debug for Proof {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, size) = match &self.source {
            ReadSource::Bytes(text) => ("bytes", text.len()),
            ReadSource::Units(units) => ("units", units.len()),
        };
        f.debug_struct("Object")
            .field("node", &self.node)
            .field("span", &self.span)
            .field("read_end", &self.read_end)
            .field("entry", &self.entry)
            .field("exit", &self.exit)
            .field("work", &self.work)
            .field("progress", &self.progress)
            .field("source_kind", &kind)
            .field("source_size", &size)
            .finish()
    }
}

impl TreeBuilder {
    // Keep the live GLR arena unshared. These bounded copies keep normal
    // links, deferred reductions, and winner selection independent of sharing.
    // The caller has already charged the copies and checked the old block.
    pub(crate) fn append_json_recovery(
        &mut self,
        roots: &mut Roots,
        old: &SyntaxTree,
        selection: &Selection,
        entry: u16,
    ) -> Closure {
        let base = self.nodes.len();
        let translate = |id| base + (id - selection.records.start);
        for id in selection.records.clone() {
            let (node, prior) = old.nodes.view(id);
            let shift = prior.bytes.wrapping_add(selection.shift);
            self.nodes.push(Node {
                term: node.term,
                packed: node.packed,
                range: node.range.start.wrapping_add_signed(shift)
                    ..node.range.end.wrapping_add_signed(shift),
                children: node
                    .children
                    .iter()
                    .map(|&id| translate(id.wrapping_add_signed(prior.ids)))
                    .collect(),
            });
        }
        let id = self.nodes.len() - 1;
        let node = &self.nodes[id];
        let closure = Closure {
            node: Some(id),
            open: node.children.first().copied(),
            close: node.children.last().copied(),
            span: selection.span.clone(),
            read_end: selection.read_end,
            entry,
            exit: selection.exit,
            work: selection.work,
            progress: None,
        };
        self.append(roots, id);
        closure
    }
}

impl SyntaxTree {
    pub(crate) fn retain_json_recovery(
        &mut self,
        parser: &Parser,
        input: &Source<'_>,
        closures: &[Closure],
        layout_claim: Option<usize>,
        work: &Work,
    ) {
        let Some(config) = &parser.json_recovery_id else {
            return;
        };
        let proofs: Vec<_> = closures
            .iter()
            .enumerate()
            .filter(|(_, closure)| closure.progress.is_none())
            .filter_map(|(index, closure)| {
                // A short closure needs a standalone packing witness or an
                // actual graft from such a witness. Packed Objects keep no proof.
                let width = if layout_claim == Some(index) {
                    MIN_WIDTH
                } else {
                    MIN_WIDTH_WITHOUT_LAYOUT
                };
                self.prove_object(input, closure, width, work)
            })
            .collect();
        if !proofs.is_empty() {
            self.json_recovery = Some(Box::new(Witnesses {
                config: Arc::clone(config),
                proofs,
                packing: None,
                packed_source: None,
                reused: false,
            }));
        }
    }

    pub(crate) fn attach_json_pack(
        &mut self,
        closures: &[Closure],
        input: &Source<'_>,
        (claim, packing): (usize, Packing),
        cost: usize,
        work: &Work,
    ) {
        // The packing allowance has already bounded input.len(), and its
        // record limit bounds the compacted arena. Charge the exact snapshot
        // copy and freezing separately from the projection itself.
        if let Some(witnesses) = &mut self.json_recovery
            && let [proof] = witnesses.proofs.as_slice()
            && closures[claim].node == Some(proof.node)
            && let Some(records) = &proof.records
            && work.try_spend(cost + input.len() + self.nodes.len())
            && let Some(source) = ReadSource::copy(input, 0..input.len())
        {
            witnesses.packed_source = Some(source);
            if !witnesses.reused {
                self.nodes.freeze_range(records.clone());
            }
            witnesses.packing = Some(packing);
        }
    }

    /// Whether the tree has a candidate that a synchronous JSON attachment
    /// can check against its next revision.
    #[doc(hidden)]
    pub fn has_json_recovery_candidate(&self) -> bool {
        self.json_recovery
            .as_ref()
            .is_some_and(|proof| proof.packing.is_some() && proof.packed_source.is_some())
    }

    /// Whether this winning tree reused a recovered Object and shares its
    /// immutable records with the previous tree. This is not strict LR reuse.
    #[doc(hidden)]
    pub fn reused_json_recovery(&self) -> bool {
        self.json_recovery
            .as_ref()
            .is_some_and(|proof| proof.reused)
    }

    pub(crate) fn share_winning_json_recovery(
        &mut self,
        closure: &Closure,
        old: &Self,
        selection: &Selection,
        work: &Work,
    ) {
        let Some(witnesses) = &mut self.json_recovery else {
            return;
        };
        let Some(records) = witnesses
            .proofs
            .iter()
            .find(|proof| {
                Some(proof.node) == closure.node
                    && proof.span == selection.span
                    && proof.read_end == selection.read_end
            })
            .and_then(|proof| proof.records.clone())
        else {
            return;
        };
        if records.len() == selection.records.len() && work.try_spend(self.nodes.len()) {
            // The live builder copied only named records. Compaction cannot
            // change their edges, and the surviving contiguous range has a
            // uniform node ID shift. Replace just this closed interval.
            self.nodes.replace_range(
                records,
                &old.nodes,
                selection.records.clone(),
                selection.shift,
            );
            witnesses.reused = true;
        }
    }

    fn prove_object(
        &self,
        input: &Source<'_>,
        closure: &Closure,
        min_width: usize,
        work: &Work,
    ) -> Option<Proof> {
        let id = closure.node?;
        if !work.try_spend(1) {
            return None;
        }
        let node = &self.nodes[id];
        if node.term != OBJECT
            || node.range != closure.span
            || node.children.first().copied() != Some(closure.open?)
            || node.children.last().copied() != Some(closure.close?)
        {
            return None;
        }
        // Bound verification even on deep or wide winning output. A recovery
        // claim needs one contained repair. An ordinary claim needs a closed
        // record block without any repair.
        let ordinary = closure.progress.is_some();
        let mut pending = vec![id];
        let mut remaining = MAX_NODES - 1;
        let mut repaired = false;
        let mut next = Some(id + 1);
        let mut first = id;
        while let Some(at) = pending.pop() {
            // Traverse in reverse postorder. An ID mismatch means that the
            // selected subtree is not one closed block of named records.
            next = (next == Some(at + 1)).then_some(at);
            first = at;
            let record = &self.nodes[at];
            remaining = remaining.checked_sub(record.children.len())?;
            if !work.try_spend(record.children.len()) {
                return None;
            }
            if record.range.start < node.range.start || record.range.end > node.range.end {
                return None;
            }
            if record.term == 0 {
                if ordinary
                    || repaired
                    || !record.range.is_empty()
                    || !record.children.is_empty()
                    || record.range.start <= node.range.start
                    || record.range.end >= node.range.end
                {
                    return None;
                }
                repaired = true;
            }
            pending.extend(record.children.iter().copied());
        }
        let read = closure.span.start..closure.read_end;
        // Charge length checking and copying only after the output is selected
        // and mandatory compaction has completed. Decline on low shared work.
        let verified = if ordinary { next.is_some() } else { repaired };
        if !verified || read.len() > MAX_READ || !work.try_spend(2 * read.len()) {
            return None;
        }
        let wide = match input {
            Source::Bytes(text) => {
                text.get(closure.span.clone())?.encode_utf16().count() >= min_width
            }
            Source::Units(_) => closure.span.len() >= min_width,
            Source::Ranged(_) => false,
        };
        if !wide {
            return None;
        }
        let source = ReadSource::copy(input, read)?;
        Some(Proof {
            node: id,
            span: closure.span.clone(),
            read_end: closure.read_end,
            entry: closure.entry,
            exit: closure.exit,
            work: closure.work,
            progress: closure.progress,
            records: next.map(|_| first..id + 1),
            staged_standalone: false,
            source,
        })
    }
}
