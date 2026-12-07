//! Restricted `cutAt` and `FragmentCursor.nodeAt` from `@lezer/lr` 1.4.13.
//! See the existing MIT notice in `src/lib.rs`.

use super::{
    MIN_LIVE_UNITS, SyntaxTree,
    pack::{Kind, Packing, Part},
};
use crate::{Parser, external::Source, parse::Work};
use std::{ops::Range, sync::Arc};

pub(crate) const MIN_GAP: usize = 128;
const MARGIN: usize = 25;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    pub(crate) node: usize,
    pub(crate) span: Range<usize>,
    pub(crate) read_end: usize,
    pub(crate) exit: u16,
    pub(crate) records: Range<usize>,
    pub(crate) shift: isize,
    pub(crate) work: usize,
}

impl SyntaxTree {
    // Both ranges must describe the same unchanged gap in the actual
    // change description for this tree's complete, normalized source.
    // This selects an exact old Object. It does not authorize an LR transition.
    pub(crate) fn select_json_recovery(
        &self,
        parser: &Parser,
        before: &Source<'_>,
        after: &Source<'_>,
        (old, new): (Range<usize>, Range<usize>),
        work: &Work,
    ) -> Option<Selection> {
        let witnesses = self.json_recovery.as_ref()?;
        let [proof] = witnesses.proofs.as_slice() else {
            return None;
        };
        let pack = witnesses.packing.as_ref()?;
        let closed_end = old.end == before.len();
        if !Arc::ptr_eq(&witnesses.config, parser.json_recovery_id.as_ref()?)
            || self.root().range() != (0..before.len())
            || old.start == 0
            || new.start == 0
            || old.end > before.len()
            || new.end > after.len()
            || closed_end != (new.end == after.len())
            || old.len() != new.len()
            || old.start > proof.span.start
            || proof.read_end > old.end
        {
            return None;
        }
        // The retained snapshot is bounded by packing work. Match it before
        // using any of its cached coordinates, even outside the unchanged gap.
        if !work.try_spend(before.len())
            || !witnesses
                .packed_source
                .as_ref()?
                .matches(before, 0..before.len())
        {
            return None;
        }
        let fragment = fragment_gap(before, &old, pack.root.span.end, work)?;
        let gap_len = fragment.len();
        let safe = if closed_end {
            // With no edit after the gap, the complete old tree supplies
            // a closed end. Apply cutAt only to the edited side.
            cut(&pack.root, fragment.start, false, work)?..fragment.end
        } else {
            pack.open_window(fragment, work)?
        };
        let candidate = pack.direct_at(pack.target.start, &safe, work)?;
        if candidate.kind != Kind::Target
            || candidate.span != pack.target
            || !work.try_spend(old.len() + (proof.read_end - proof.span.start))
            || !proof
                .source
                .matches(before, proof.span.start..proof.read_end)
        {
            return None;
        }
        let matches = match (before, after) {
            (Source::Bytes(a), Source::Bytes(b)) => a.get(old.clone())? == b.get(new.clone())?,
            (Source::Units(a), Source::Units(b)) => a.get(old.clone())? == b.get(new.clone())?,
            _ => false,
        };
        if !matches {
            return None;
        }
        // The exact gap has the same UTF-16 width and no CR. Only the short
        // outer edges can change the total width or introduce CR. No new
        // whole-source offset map is needed, even when the edit shifts the gap.
        let (prefix, suffix) = edge_units(after, &new, work)?;
        if prefix + gap_len + suffix < MIN_LIVE_UNITS {
            return None;
        }
        // Exact gap equality also proves equality of the complete saved read.
        // Translate in native offsets; the cuts above use UTF-16.
        let map = |pos| new.start + (pos - old.start);
        Some(Selection {
            node: proof.node,
            span: map(proof.span.start)..map(proof.span.end),
            read_end: map(proof.read_end),
            exit: proof.exit,
            records: proof.records.clone()?,
            shift: new.start as isize - old.start as isize,
            work: proof.work,
        })
    }
}

pub(super) fn fragment_gap(
    source: &Source<'_>,
    native: &Range<usize>,
    whole_units: usize,
    work: &Work,
) -> Option<Range<usize>> {
    let (prefix, suffix) = edge_units(source, native, work)?;
    let end = whole_units.checked_sub(suffix)?;
    (end.saturating_sub(prefix) >= MIN_GAP).then_some(prefix..end)
}

fn edge_units(source: &Source<'_>, gap: &Range<usize>, work: &Work) -> Option<(usize, usize)> {
    let tail = source.len().checked_sub(gap.end)?;
    // Charge checking for CR and, for byte input, counting exact UTF-16 units.
    if !work.try_spend(gap.start.saturating_add(tail).saturating_mul(2)) {
        return None;
    }
    let count = |range: Range<usize>| match source {
        Source::Bytes(text) => {
            let edge = text.get(range)?;
            (!edge.as_bytes().contains(&b'\r')).then(|| edge.encode_utf16().count())
        }
        Source::Units(units) => {
            let edge = units.get(range)?;
            (!edge.contains(&u16::from(b'\r'))).then_some(edge.len())
        }
        Source::Ranged(_) => None,
    };
    Some((count(0..gap.start)?, count(gap.end..source.len())?))
}

impl Packing {
    // These are old tree coordinates; moving a fragment translates its cuts
    // and its Object by the same UTF-16 offset. The endpoints are inclusive.
    pub(super) fn open_window(&self, gap: Range<usize>, work: &Work) -> Option<Range<usize>> {
        Some(cut(&self.root, gap.start, false, work)?..cut(&self.root, gap.end, true, work)?)
    }

    pub(super) fn fragment_window(
        &self,
        gap: Range<usize>,
        open_start: bool,
        work: &Work,
    ) -> Option<Range<usize>> {
        if open_start {
            self.open_window(gap, work)
        } else {
            Some(gap.start..cut(&self.root, gap.end, true, work)?)
        }
    }

    pub(super) fn direct_at(&self, pos: usize, safe: &Range<usize>, work: &Work) -> Option<&Part> {
        if pos < safe.start || pos >= safe.end {
            return None;
        }
        fn scan<'a>(
            parent: &'a Part,
            pos: usize,
            safe: &Range<usize>,
            work: &Work,
        ) -> Option<Option<&'a Part>> {
            for part in &parent.children {
                if !work.try_spend(1) {
                    return None;
                }
                if part.span.start > pos {
                    break;
                }
                // FragmentCursor never enters packed buffers. Ordered,
                // disjoint siblings also make this result independent of
                // earlier queries at smaller positions in this fragment.
                if part.kind != Kind::Buffer && part.span.end >= pos {
                    if part.span.start == pos && part.span.end <= safe.end {
                        return Some(Some(part));
                    }
                    if let Some(found) = scan(part, pos, safe, work)? {
                        return Some(Some(found));
                    }
                }
            }
            Some(None)
        }
        scan(&self.root, pos, safe, work)?
    }
}

// `moveTo(pos)` starts strictly inside a node. Then try a directional child,
// or ascend past invalid nodes, testing siblings before descending again.
fn cut(root: &Part, pos: usize, left: bool, work: &Work) -> Option<usize> {
    let mut cursor = Cursor {
        root,
        path: Vec::new(),
    };
    while cursor.enter(false, |p| p.span.start < pos && p.span.end > pos, work)? {}
    loop {
        if cursor.enter(
            left,
            |p| {
                if left {
                    p.span.start < pos
                } else {
                    p.span.end > pos
                }
            },
            work,
        )? {
            continue;
        }
        loop {
            if !work.try_spend(1) {
                return None;
            }
            let part = cursor.current();
            if part.term() != Some(0) {
                if left && part.span.end < pos {
                    return Some(
                        part.span
                            .end
                            .saturating_sub(1)
                            .min(pos.saturating_sub(MARGIN)),
                    );
                }
                if !left && part.span.start > pos {
                    return Some((part.span.start + 1).max(pos + MARGIN).min(root.span.end));
                }
            }
            if cursor.sibling(left) {
                break;
            }
            if cursor.path.pop().is_none() {
                return Some(if left { 0 } else { root.span.end });
            }
        }
    }
}

struct Cursor<'a> {
    root: &'a Part,
    path: Vec<Level<'a>>,
}

struct Level<'a> {
    siblings: Vec<&'a Part>,
    index: usize,
}

impl<'a> Cursor<'a> {
    fn current(&self) -> &'a Part {
        self.path
            .last()
            .map_or(self.root, |level| level.siblings[level.index])
    }

    fn enter(
        &mut self,
        left: bool,
        predicate: impl Fn(&Part) -> bool,
        work: &Work,
    ) -> Option<bool> {
        let children = &self.current().children;
        if !work.try_spend(1 + children.len()) {
            return None;
        }
        let mut siblings = Vec::with_capacity(children.len());
        for child in children {
            if child.kind == Kind::Buffer {
                if !work.try_spend(child.children.len()) {
                    return None;
                }
                siblings.extend(&child.children);
            } else {
                siblings.push(child);
            }
        }
        let index = if left {
            siblings.iter().rposition(|p| predicate(p))
        } else {
            siblings.iter().position(|p| predicate(p))
        };
        if let Some(index) = index {
            self.path.push(Level { siblings, index });
        }
        Some(index.is_some())
    }

    fn sibling(&mut self, left: bool) -> bool {
        let Some(level) = self.path.last_mut() else {
            return false;
        };
        if left && level.index > 0 {
            level.index -= 1;
        } else if !left && level.index + 1 < level.siblings.len() {
            level.index += 1;
        } else {
            return false;
        }
        true
    }
}
