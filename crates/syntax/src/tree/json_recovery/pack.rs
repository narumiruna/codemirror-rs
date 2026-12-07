//! Restricted projection of the winning JSON records, not a second syntax tree.
//! Reference: `@lezer/common` 1.5.7 (`buildTree`), MIT notice in `src/lib.rs`.

use super::{BUFFER, Closure, MIN_WIDTH, OBJECT, UnitOffsets};
use crate::{
    external::Source,
    parse::Work,
    tree::{Roots, TreeBuilder},
};
use std::ops::Range;

pub(crate) const PACK_WORK: usize = 32_768;
pub(super) const MAX_RECORDS: usize = 128;
const MAX_DEPTH: usize = 24;
pub(super) const FIRST_REPEAT: u16 = 17;
pub(super) const LAST_REPEAT: u16 = 18;

pub(crate) struct Packing {
    pub(super) root: Part,
    pub(super) target: Range<usize>,
    #[cfg(test)]
    pub(super) records: Vec<Record>,
}

#[derive(Debug)]
pub(super) struct Record {
    pub(super) term: u16,
    pub(super) span: Range<usize>,
    pub(super) size: usize, // Subtree size in records, or the staged reuse sentinel.
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Tree(u16),
    Target,
    Reused(u16),
    Buffer,
    Packed(u16),
}

#[derive(Debug)]
pub(super) struct Part {
    pub(super) kind: Kind,
    pub(super) span: Range<usize>,
    pub(super) children: Vec<Self>,
}

impl Part {
    fn new(kind: Kind, span: Range<usize>, children: Vec<Self>, work: &Work) -> Option<Self> {
        // The cut cursor can treat buffers as transparent only with ordered,
        // contained children. Decline overlapping recovery output.
        if !work.try_spend(1 + children.len()) || span.start > span.end {
            return None;
        }
        let mut end = span.start;
        for child in &children {
            if child.span.start < end || child.span.end > span.end {
                return None;
            }
            end = child.span.end;
        }
        Some(Self {
            kind,
            span,
            children,
        })
    }

    pub(super) fn term(&self) -> Option<u16> {
        match self.kind {
            Kind::Tree(term) | Kind::Packed(term) | Kind::Reused(term) => Some(term),
            Kind::Target => Some(OBJECT),
            Kind::Buffer => None,
        }
    }
}

impl TreeBuilder {
    pub(crate) fn pack_json(
        &self,
        mut roots: Roots,
        source: &Source<'_>,
        closures: &[Closure],
        reused: Option<usize>,
        work: &Work,
    ) -> Option<(usize, Packing)> {
        if closures.is_empty() || roots.len > MAX_RECORDS || !work.try_spend(roots.len) {
            return None;
        }
        let mut ids = Vec::with_capacity(roots.len);
        while let Some(id) = self.pop(&mut roots) {
            ids.push(id);
        }
        ids.reverse();
        let mut selected = Selected {
            builder: self,
            offsets: UnitOffsets::new(source, work)?,
            closures,
            records: Vec::new(),
            target: None,
            errors: 0,
            work,
        };
        for id in ids {
            selected.visit(id, 0..source.len(), 0)?;
        }
        let (claim, target) = selected.target?;
        let span = selected.records[target].span.clone();
        let short = span.len() <= BUFFER;
        let graft = reused == Some(claim);
        // A graft already has a proof for the target's single repair. Do not
        // repack a short graft: its upstream reuse record stops buffer scans,
        // but the same short span in ordinary output need not stop them.
        if (selected.errors != 1 && !graft) || span.len() < MIN_WIDTH || (short && graft) {
            return None;
        }
        let packing = Packing::build(selected.records, selected.offsets.len, target, work)?;
        // Width alone cannot distinguish a short Tree from a packed entry.
        // Require the exact standalone Object before retaining its layout.
        // The selector will still check the actual cuts for the next edit.
        if short
            && !packing
                .direct_at(span.start, &packing.root.span, work)
                .is_some_and(|part| part.kind == Kind::Target && part.span == span)
        {
            return None;
        }
        Some((claim, packing))
    }
}

struct Selected<'a> {
    builder: &'a TreeBuilder,
    offsets: UnitOffsets,
    closures: &'a [Closure],
    records: Vec<Record>,
    target: Option<(usize, usize)>,
    errors: usize,
    work: &'a Work,
}

impl Selected<'_> {
    fn visit(&mut self, id: usize, within: Range<usize>, depth: usize) -> Option<usize> {
        if depth == MAX_DEPTH
            || self.records.len() == MAX_RECORDS
            || !self.work.try_spend(1 + self.closures.len())
        {
            return None;
        }
        let node = &self.builder.nodes[id];
        // Unknown types include native lookahead barriers. The winning branch
        // must also have zero distant lookahead (barriers can be sunk).
        if node.term > LAST_REPEAT || node.range.start < within.start || node.range.end > within.end
        {
            return None;
        }
        let deferred = &self.builder.deferred;
        let span = if deferred.is_empty() {
            None
        } else {
            if !self.work.try_spend(deferred.len().ilog2() as usize + 2) {
                return None;
            }
            deferred
                .binary_search_by_key(&id, |s| s.node)
                .ok()
                .map(|i| &deferred[i])
        };
        let count = span.map_or(node.children.len(), |s| s.count);
        if count > MAX_RECORDS || !self.work.try_spend(count) {
            return None;
        }
        let before = self.records.len();
        let mut start = node.range.start;
        if let Some(span) = span {
            let mut children = Vec::with_capacity(count);
            let mut link = Some(span.tail);
            for _ in 0..count {
                let (id, prev) = self.builder.links[link?];
                children.push(id);
                link = prev;
            }
            for child in children.into_iter().rev() {
                start = self.visit(child, start..node.range.end, depth + 1)?;
            }
        } else {
            for &child in &node.children {
                start = self.visit(child, start..node.range.end, depth + 1)?;
            }
        }
        let at = self.records.len();
        if at == MAX_RECORDS {
            return None;
        }
        if let Some(claim) = self.closures.iter().position(|c| c.node == Some(id)) {
            if self.target.is_some() || node.term != OBJECT {
                return None;
            }
            self.target = Some((claim, at));
        }
        self.errors += usize::from(node.term == 0);
        self.records.push(Record {
            term: node.term,
            span: self.offsets.at(node.range.start)?..self.offsets.at(node.range.end)?,
            size: at - before + 1,
        });
        Some(node.range.end)
    }
}

impl Packing {
    pub(super) fn build(
        records: Vec<Record>,
        len: usize,
        target: usize,
        work: &Work,
    ) -> Option<Self> {
        Self::build_with_reuse(records, len, target, &[], work)
    }

    pub(super) fn build_with_reuse(
        records: Vec<Record>,
        len: usize,
        target: usize,
        reused: &[(usize, u16)],
        work: &Work,
    ) -> Option<Self> {
        let mut builder = Pack {
            pos: records.len(),
            records: &records,
            target,
            reused,
            work,
        };
        let mut children = Vec::new();
        while builder.pos > 0 {
            children.push(builder.take(0, None)?);
        }
        children.reverse();
        Some(Self {
            root: Part::new(Kind::Tree(1), 0..len, children, work)?,
            target: records.get(target)?.span.clone(),
            #[cfg(test)]
            records,
        })
    }
}

const REUSE: usize = crate::tree::cold::Record::REUSE;

struct Pack<'a> {
    pos: usize,
    records: &'a [Record],
    target: usize,
    reused: &'a [(usize, u16)],
    work: &'a Work,
}

impl Pack<'_> {
    fn take(&mut self, floor: usize, in_repeat: Option<u16>) -> Option<Part> {
        if !self.work.try_spend(1) {
            return None;
        }
        let r = &self.records[self.pos - 1];
        if r.size == REUSE {
            self.pos -= 1;
            return Part::new(Kind::Reused(r.term), r.span.clone(), Vec::new(), self.work);
        }
        if r.span.len() <= BUFFER
            && let Some(start) = self.find_buffer(floor, in_repeat)?
        {
            let span = self.records[start.first].span.start..r.span.end;
            let children = self.copy_buffer(start.floor)?;
            if children.is_empty() {
                return None;
            }
            return Part::new(Kind::Buffer, span, children, self.work);
        }
        let kind = if self.pos - 1 == self.target && r.term == OBJECT {
            Kind::Target
        } else {
            Kind::Tree(r.term)
        };
        let limit = self.pos.checked_sub(r.size)?;
        if limit < floor {
            return None;
        }
        let repeat = (r.term >= FIRST_REPEAT).then_some(r.term);
        self.pos -= 1;
        let mut children = Vec::new();
        let mut group = 0;
        let mut end = r.span.end;
        while self.pos > limit {
            let prev = &self.records[self.pos - 1];
            if Some(prev.term) == repeat {
                if !self.work.try_spend(1) {
                    return None;
                }
                if end.checked_sub(prev.span.end)? >= BUFFER {
                    self.make_group(r.term, &mut children, group, prev.span.end..end)?;
                    group = children.len();
                    end = prev.span.end;
                }
                self.pos -= 1;
            } else {
                children.push(self.take(limit, repeat)?);
            }
        }
        if self.pos != limit {
            return None;
        }
        if group > 0 {
            if group < children.len() {
                self.make_group(r.term, &mut children, group, r.span.start..end)?;
            }
            // The pin's balance threshold is ceil(total * 1.5 / 8).
            // With <=5 unit-weight children it is 1: no split or merge.
            if children.len() > 5 || !self.work.try_spend(children.len()) {
                return None;
            }
            for child in &children {
                if child.kind == kind
                    && (!self.work.try_spend(child.children.len())
                        || child.children.iter().all(|c| c.kind == kind))
                {
                    return None;
                }
            }
            if children.len() == 1 && children[0].kind == kind && children[0].span == r.span {
                return children.pop();
            }
        }
        children.reverse();
        Part::new(kind, r.span.clone(), children, self.work)
    }

    fn make_group(
        &self,
        term: u16,
        children: &mut Vec<Part>,
        from: usize,
        span: Range<usize>,
    ) -> Option<()> {
        let mut group = children.split_off(from);
        group.reverse();
        children.push(Part::new(Kind::Tree(term), span, group, self.work)?);
        Some(())
    }

    // Scan backwards over siblings. Within a repeat the last usable boundary
    // is either a same-type repeat record or the start of the parent.
    fn find_buffer(&self, floor: usize, repeat: Option<u16>) -> Option<Option<BufferStart>> {
        let mut at = self.pos;
        let min = self.records[at - 1].span.end.saturating_sub(BUFFER);
        let mut first = at - 1;
        let mut result = None;
        while at > floor {
            if !self.work.try_spend(1 + self.reused.len().saturating_sub(1)) {
                return None;
            }
            let r = &self.records[at - 1];
            if r.size == REUSE {
                break;
            }
            if Some(r.term) == repeat {
                result = Some(BufferStart { first, floor: at });
                at -= 1;
            } else {
                let start = at.checked_sub(r.size)?;
                if start < floor || r.span.start < min {
                    break;
                }
                if self
                    .reused
                    .iter()
                    .any(|&(index, _)| (start..at - 1).contains(&index))
                {
                    break;
                }
                first = at - 1;
                at = start;
            }
        }
        if repeat.is_none() || at == floor {
            result = Some(BufferStart { first, floor: at });
        }
        Some(result.filter(|r| self.pos - r.floor > 1))
    }

    fn copy_buffer(&mut self, floor: usize) -> Option<Vec<Part>> {
        let mut out = Vec::new();
        while self.pos > floor {
            if !self.work.try_spend(1) {
                return None;
            }
            self.pos -= 1;
            let r = &self.records[self.pos];
            // Anonymous repeat boundaries do not occupy entries in a buffer.
            if r.term < FIRST_REPEAT {
                let start = (self.pos + 1).checked_sub(r.size)?;
                if start < floor {
                    return None;
                }
                let children = self.copy_buffer(start)?;
                out.push(Part::new(
                    Kind::Packed(r.term),
                    r.span.clone(),
                    children,
                    self.work,
                )?);
            }
        }
        out.reverse();
        Some(out)
    }
}

struct BufferStart {
    first: usize,
    floor: usize,
}
