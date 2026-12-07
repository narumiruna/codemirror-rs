//! Consume live SQL fragments and publish only the winning branch's records.
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    sync::Arc,
};

use super::{Cache, Candidate, SCRIPT, proxy_term};
use crate::tree::{Arena, Node, Roots, SyntaxTree, TreeBuilder, cold::Record};

#[derive(Default)]
pub(crate) struct Publication {
    pub(crate) reused: usize,
    pub(super) repeats: Vec<Candidate>,
    pub(super) ids: Option<Vec<usize>>,
    pub(super) buffers: Vec<Range<usize>>,
}

impl TreeBuilder {
    pub(crate) fn sql_repeat_after_skip(&self, roots: &Roots, reduce_pos: usize) -> bool {
        roots
            .tail
            .is_some_and(|link| self.node_end(self.links[link].0) <= reduce_pos)
    }

    pub(in crate::tree) fn checked_sql_record(&self, id: usize, r: Record) -> bool {
        let node = &self.nodes[id];
        node.term == proxy_term((r.id % 64) as u16)
            && node.range == (r.start..r.end)
            && node.children.as_slice() == [id - 1]
            && self.nodes[id - 1].term == SCRIPT
            && self.nodes[id - 1].range == (r.start..r.start)
            && self.nodes[id - 1].children.is_empty()
    }

    pub(crate) fn sql_fragment(
        &mut self,
        roots: &mut Roots,
        term: u16,
        span: Range<usize>,
        physical: Option<Receipt>,
    ) {
        // Script is never a grammar child. This private marker survives GLR
        // winner compaction and staged closes. A matching term and span on
        // another branch do not establish the identity of a graft.
        let marker = self.nodes.len();
        if self.records_repeats {
            if let Some(physical) = physical {
                self.sql_records.push((marker + 1, physical));
            } else {
                self.incomplete_records = true;
            }
        }
        self.nodes.push(Node {
            term: SCRIPT,
            packed: false,
            range: span.start..span.start,
            children: Vec::new(),
        });
        self.append(roots, self.nodes.len());
        self.nodes.push(Node {
            // Named proxies survive the named-view compactor. A proxy is
            // decoded only when its private Script child survives as well.
            term: proxy_term(term),
            packed: false,
            range: span,
            children: vec![marker],
        });
    }
}

#[derive(Clone)]
pub(crate) enum Receipt {
    One(Record),
    Group(Arc<[Record]>),
}

impl Receipt {
    pub(crate) fn records(&self) -> &[Record] {
        match self {
            Self::One(r) => std::slice::from_ref(r),
            Self::Group(rs) => rs,
        }
    }
}

#[derive(Default)]
pub(crate) struct Grafts {
    // (input donor index, physical cache)
    pub(super) caches: Vec<(usize, Arc<Cache>)>,
    pub(super) available: BTreeMap<usize, Vec<Choice>>,
    used: BTreeMap<(usize, u16, usize), Choice>,
    pub(super) cut_buffers: BTreeMap<usize, (usize, usize)>,
    next_start: usize,
    pub(super) group_budget: usize,
    explicit: bool,
}

#[derive(Clone)]
pub(super) struct Choice {
    pub candidate: Candidate,
    pub shift: isize,
    pub cache: usize,
}

impl Grafts {
    pub(crate) fn prefix_only(&self, gaps: &[super::Gap]) -> bool {
        gaps.first().is_some_and(|(a, b)| {
            a.start == 0
                && b.start == 0
                && self
                    .available
                    .last_key_value()
                    .is_some_and(|(start, _)| *start < b.end)
        })
    }

    pub(crate) fn add_donor(&mut self, mut donor: Self, index: usize) {
        self.explicit = true;
        if let Some((_, cache)) = donor.caches.pop() {
            let slot = self.caches.len();
            self.caches.push((index, cache));
            for entries in donor.available.values_mut() {
                for c in entries {
                    c.cache = slot;
                }
            }
            self.available.append(&mut donor.available);
            self.cut_buffers.append(&mut donor.cut_buffers);
            self.group_budget = self.group_budget.saturating_add(donor.group_budget);
        }
    }

    pub(crate) fn context_hash(&self, start: usize, term: u16, len: usize) -> Option<i64> {
        self.used.get(&(start, term, len))?.candidate.hash
    }

    pub(crate) fn eligible(&self) -> bool {
        !self.caches.is_empty()
    }

    pub(crate) fn receipt(&mut self, start: usize, term: u16, len: usize) -> Option<Receipt> {
        let Choice {
            candidate: root,
            shift,
            cache,
        } = self.used.get(&(start, term, len))?.clone();
        let make = |c: &Candidate| {
            Some(Record {
                id: c.ahead.checked_mul(64)?.checked_add(usize::from(term))?,
                start: c.span.start.wrapping_add_signed(shift),
                end: c.span.end.wrapping_add_signed(shift),
                size: Record::SQL_REUSE,
            })
        };
        if root.parts.is_none() {
            return Some(Receipt::One(make(&root)?));
        }
        // Only materialize the physical grouping, never the packed rows in
        // a leaf. Bound the combined optional effort of competing branches.
        enum Visit {
            Enter(Candidate),
            Leave(Record, usize),
        }
        let mut todo = vec![Visit::Enter(root)];
        let mut packet = Vec::new();
        while let Some(visit) = todo.pop() {
            match visit {
                Visit::Enter(c) => {
                    let r = make(&c)?;
                    self.used
                        .entry((r.start, term, r.end - r.start))
                        .or_insert_with(|| Choice {
                            candidate: c.clone(),
                            shift,
                            cache,
                        });
                    if let Some(parts) = &c.parts {
                        self.group_budget = self.group_budget.checked_sub(parts.len() + 1)?;
                        todo.push(Visit::Leave(r, packet.len()));
                        for p in parts.iter().rev() {
                            let mut child = p.clone();
                            child.span =
                                child.span.start + c.span.start..child.span.end + c.span.start;
                            child.records = child.records.start + c.records.start
                                ..child.records.end + c.records.start;
                            todo.push(Visit::Enter(child));
                        }
                    } else {
                        packet.push(r);
                    }
                }
                Visit::Leave(mut r, base) => {
                    r.size -= packet.len() - base;
                    packet.push(r);
                }
            }
        }
        Some(Receipt::Group(packet.into()))
    }

    pub(crate) fn take<E>(
        &mut self,
        at: usize,
        recover: bool,
        hash: Option<i64>,
        repeat_only: bool,
        after: usize,
        mut goto: impl FnMut(u16) -> Result<Option<u16>, E>,
    ) -> Result<Option<(u16, u16, usize)>, E> {
        if at < self.next_start {
            return Ok(None);
        }
        if !repeat_only
            && let Some((_, &(cut, end))) = self.cut_buffers.range(..=at).next_back()
            && at < cut
        {
            self.next_start = end;
            return Ok(None);
        }
        if let Some(nodes) = self.available.get(&at) {
            for choice in nodes {
                let candidate = &choice.candidate;
                if (self.explicit || !candidate.recovered || recover)
                    && hash.is_none_or(|h| candidate.hash == Some(h))
                    && (!repeat_only || candidate.forest.is_some())
                    && at + candidate.span.len() > after
                    && let Some(exit) = goto(candidate.term)?
                {
                    self.used
                        .insert((at, candidate.term, candidate.span.len()), choice.clone());
                    return Ok(Some((exit, candidate.term, at + candidate.span.len())));
                }
            }
        }
        Ok(None)
    }

    // Expand only placeholders reachable from the selected roots. Losing
    // GLR branches and staged EOF closes do not own any shared records.
    pub(crate) fn publish(
        &self,
        tree: &mut SyntaxTree,
        mut shared_records: impl FnMut(usize, Range<usize>, usize),
    ) -> Publication {
        if self.used.is_empty() {
            return Publication::default();
        }
        let mut nodes = Arena::default();
        let count = tree.nodes.len();
        let mut ids = Vec::with_capacity(count);
        let mut forests = HashMap::<usize, Vec<usize>>::new();
        let mut repeats = Vec::new();
        let mut buffers = Vec::new();
        let mut shared = 0;
        for mut n in tree.nodes.unshared().drain(..) {
            if n.term == SCRIPT && ids.len() + 1 < count && n.children.is_empty() {
                ids.push(usize::MAX);
                continue;
            }
            if let [child] = n.children.as_slice()
                && ids[*child] == usize::MAX
            {
                let term = if n.term <= 3 { n.term + 31 } else { n.term };
                let Choice {
                    candidate: c,
                    shift,
                    cache,
                } = &self.used[&(n.range.start, term, n.range.len())];
                let (donor, cache) = &self.caches[*cache];
                let base = nodes.len();
                if let Some(roots) = &c.forest {
                    forests.insert(ids.len(), roots.iter().map(|r| base + r).collect());
                }
                let start = cache.nodes.partition_point(|n| n.span.start < c.span.start);
                for nested in cache.nodes[start..]
                    .iter()
                    .take_while(|n| n.span.start < c.span.end)
                {
                    if nested.forest.is_some()
                        && nested.records.start >= c.records.start
                        && nested.records.end <= c.records.end
                        && nested.span.end <= c.span.end
                    {
                        let mut next = nested.clone();
                        next.records = base + (nested.records.start - c.records.start)
                            ..base + (nested.records.end - c.records.start);
                        next.span = nested.span.start.wrapping_add_signed(*shift)
                            ..nested.span.end.wrapping_add_signed(*shift);
                        repeats.push(next);
                    }
                }
                let from = cache.buffers.partition_point(|b| b.start < c.span.start);
                buffers.extend(
                    cache.buffers[from..]
                        .iter()
                        .take_while(|b| b.end <= c.span.end)
                        .map(|b| {
                            b.start.wrapping_add_signed(*shift)..b.end.wrapping_add_signed(*shift)
                        }),
                );
                nodes.share(&cache.records, c.records.clone(), *shift);
                shared_records(*donor, c.records.clone(), base);
                shared += 1;
            } else {
                if n.children.iter().any(|id| forests.contains_key(id)) {
                    let mut flat = Vec::new();
                    for id in n.children {
                        if let Some(roots) = forests.get(&id) {
                            flat.extend_from_slice(roots);
                        } else {
                            flat.push(ids[id]);
                        }
                    }
                    n.children = flat;
                } else {
                    for child in &mut n.children {
                        *child = ids[*child];
                    }
                }
                nodes.push(n);
            }
            ids.push(nodes.len() - 1);
        }
        tree.nodes = nodes;
        Publication {
            reused: shared,
            repeats,
            buffers,
            ids: tree.cold_layout.is_some().then_some(ids),
        }
    }
}
