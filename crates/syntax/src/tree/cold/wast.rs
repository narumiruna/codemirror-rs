//! Fragment objects from the reachable, packed publication. The preorder
//! index tracks placements; the immutable object (including packed words) lives
//! in its own allocation. Importing a generation never links old caches.
use std::{collections::HashMap, ops::Range, sync::Arc};

use super::{Body, Builder, Frame, Object, ParseError, Parser, Record, SyntaxTree, Work};
use crate::tree::{Arena, Node, Roots, TreeBuilder};

mod input;
pub(crate) use input::UnitView;
mod storage;
pub use storage::NodeValues;
use storage::Stored;
mod select;
pub(crate) use select::Cursor;
pub use select::PhysicalFragments;

/// Virtual tape IDs. A source is indexed once regardless of the number of
/// mapped gaps. No generation copies another generation's placement table.
#[derive(Default)]
pub(crate) struct Sources {
    sources: Vec<(usize, Arc<Cache>)>,
}

impl Sources {
    fn push(&mut self, cache: Arc<Cache>) -> usize {
        let base = self.sources.last().map_or(0, |(n, c)| n + c.entries.len());
        self.sources.push((base, cache));
        self.sources.len() - 1
    }

    fn resolve(&self, id: usize) -> (&Cache, usize) {
        let i = self.sources.partition_point(|(base, _)| *base <= id) - 1;
        let (base, cache) = &self.sources[i];
        (cache, id - base)
    }
}

#[derive(Clone, Debug)]
struct Entry {
    // Child IDs in this object are preorder offsets from its own entry.
    object: Arc<Stored>,
    hash: i64,
    depth: usize,
    start: usize,
    stop: usize,
    records: Range<usize>,
}
impl Entry {
    fn object(&self) -> &Object {
        &self.object.data
    }
    fn end(&self) -> usize {
        self.start + (self.object().end - self.object().start)
    }
    fn lookahead_fits(&self, gap_end: usize) -> bool {
        match self.object().body {
            Body::Tree { ahead, .. } if ahead > self.object().end => {
                self.end().saturating_add(ahead - self.object().end) < gap_end
            }
            _ => true,
        }
    }
    fn term(&self) -> Option<u16> {
        match self.object().body {
            Body::Tree { term, .. } => Some(term as u16),
            Body::Buffer(_) => None,
        }
    }
}

/// Node identities and service properties of one configured language.
#[derive(Debug)]
pub(crate) struct PhysicalRows {
    pub(crate) keys: Box<[usize]>,
    pub(crate) value: Arc<dyn std::any::Any + Send + Sync>,
}

#[derive(Debug)]
pub(crate) struct Cache {
    entries: Vec<Entry>,
    // One configured node type per physical object; absent on unkeyed parsers.
    node_types: Vec<Arc<PhysicalRows>>,
    mixed_types: bool,
    // First missing grammar row, after this many named preorder visits.
    packed_type_fault: Option<(usize, u16, Range<usize>)>,
    min_repeat: usize,
    nodes: Arena<Node>,
    first: Vec<usize>,
    errors: Vec<usize>,
    source: Provenance,
}

#[derive(Debug)]
struct Provenance {
    names: Arc<[Box<str>]>,
    holes: Vec<Range<usize>>,
    doc_len: usize,
    leaves: Vec<Range<usize>>,
    input: Box<[u16]>,
    complete: bool,
}

/// One physical object in preorder, including anonymous Trees and TreeBuffers.
#[doc(hidden)]
pub struct WastObject<'a>(&'a Entry);
impl WastObject<'_> {
    pub fn depth(&self) -> usize {
        self.0.depth
    }
    pub fn term(&self) -> Option<u16> {
        self.0.term()
    }
    pub fn range(&self) -> Range<usize> {
        self.0.start..self.0.end()
    }
    /// Postorder interval of the named view backed by this physical object.
    pub fn records(&self) -> Range<usize> {
        self.0.records.clone()
    }
    pub fn context_hash(&self) -> i64 {
        self.0.hash
    }
    pub fn lookahead(&self) -> usize {
        match self.0.object().body {
            Body::Tree { ahead, .. } => ahead.saturating_sub(self.0.object().end),
            Body::Buffer(_) => 0,
        }
    }
    pub fn words(&self) -> &[[u16; 4]] {
        match &self.0.object().body {
            Body::Buffer(data) => data,
            _ => &[],
        }
    }
    pub fn same_object(&self, other: &Self) -> bool {
        std::ptr::eq(self.0.object(), other.0.object())
    }
}
impl SyntaxTree {
    #[doc(hidden)]
    pub fn has_fragment_objects(&self) -> bool {
        self.wast.is_some()
    }

    #[doc(hidden)]
    pub fn packed_type_fault(&self) -> Option<(usize, u16, Range<usize>)> {
        self.wast.as_ref()?.packed_type_fault.clone()
    }

    /// Visit the effective property table of named records in postorder.
    /// A reused parent can contain a configured child from an older donor.
    #[doc(hidden)]
    pub fn visit_physical_rows<T: 'static>(&self, mut visit: impl FnMut(Range<usize>, &T)) {
        let Some(cache) = self.wast.as_ref().filter(|c| c.mixed_types) else {
            return;
        };
        let mut pending = Vec::<usize>::new();
        let mut emit = |i: usize, range: Range<usize>| {
            if !range.is_empty()
                && let Some(value) = cache.node_types[i].value.downcast_ref::<T>()
            {
                visit(range, value);
            }
        };
        for (i, e) in cache.entries.iter().enumerate() {
            while pending.last().is_some_and(|p| cache.entries[*p].stop <= i) {
                let p = pending.pop().unwrap();
                let end = cache.entries[p].records.end;
                emit(p, end - 1..end);
            }
            match &e.object().body {
                Body::Buffer(_) => emit(i, e.records.clone()),
                Body::Tree { term, .. } if *term < cache.min_repeat => pending.push(i),
                _ => {}
            }
        }
        for p in pending.into_iter().rev() {
            let end = cache.entries[p].records.end;
            emit(p, end - 1..end);
        }
    }

    #[doc(hidden)]
    pub fn wast_objects(&self) -> impl Iterator<Item = WastObject<'_>> {
        self.wast
            .iter()
            .flat_map(|c| c.entries.iter().map(WastObject))
    }
}

pub(super) struct Import<'a> {
    cache: &'a Sources,
    // Actual placements emitted from reuse records, not a search by span.
    proxies: HashMap<usize, (usize, isize)>,
}

pub(crate) enum Publication {
    Prefix,
    Complete,
    // The synchronous WAST adapter uses a separate deep-App proof.
    Structural,
}

pub(crate) fn build(
    parser: &Parser,
    tape: [&[Record]; 2],
    end: usize,
    work: &Work,
    input: UnitView<'_>,
    old: Option<&Sources>,
    publication: Publication,
) -> Result<Option<SyntaxTree>, ParseError> {
    let mut b = Builder::new(parser, tape, end, work);
    b.packed_json_terms = parser.json_recovery_id.as_ref().map(|_| parser.eof);
    b.wast = old.map(|cache| Import {
        cache,
        proxies: HashMap::new(),
    });
    let root = b.build(usize::from(parser.top_rule[1]))?;
    let Some(mut tree) = b.publish(root, parser)? else {
        return Ok(None);
    };
    // Keep the existing deep-App proofs for layouts without balanced lists.
    if !matches!(publication, Publication::Structural)
        || b.objects
            .iter()
            .any(|o| o.weight > 1 && matches!(o.body, Body::Tree { term, .. } if term >= b.named))
        || old.is_some()
    {
        b.capture(
            root,
            &mut tree,
            input,
            !matches!(publication, Publication::Prefix),
        )?;
    }
    Ok(Some(tree))
}

impl Builder<'_> {
    pub(super) fn import_wast_object(
        &mut self,
        frame: &mut Frame,
        r: Record,
    ) -> Result<usize, ParseError> {
        let (cache, local) = self.wast.as_ref().unwrap().cache.resolve(r.id);
        self.unknown_packed_term |= cache.packed_type_fault.is_some();
        let base_id = r.id - local;
        let e = &cache.entries[local];
        let term = usize::from(e.term().expect("reused Tree"));
        let shift = r.start as isize - e.start as isize;
        if term == frame.record.id && term >= self.named {
            if frame.group_start < frame.children.len() {
                self.repeat_leaf(frame, r.end)?;
            }
            frame.group_start = frame.children.len() + 1;
            frame.group_end = r.start;
            frame.group_ahead = self.ahead;
        }
        // Only equal-term balancing groups can be opened by balanceRange.
        // A leaf Tree, including all its TreeBuffers, stays opaque.
        let mut todo = vec![(local, None)];
        let mut ready = Vec::new();
        while let Some((i, base)) = todo.pop() {
            let e = &cache.entries[i];
            let o = e.object();
            if base.is_none() && o.weight > 1 {
                self.push(&mut todo, (i, Some(ready.len())))?;
                let from = todo.len();
                let mut child = i + 1;
                while child < e.stop {
                    self.push(&mut todo, (child, None))?;
                    child = cache.entries[child].stop;
                }
                todo[from..].reverse();
                continue;
            }
            let children = base.map_or_else(Vec::new, |b| ready.split_off(b));
            let Body::Tree { term, ahead, .. } = o.body else {
                unreachable!("same-term group")
            };
            let start = e.start.wrapping_add_signed(shift);
            let end = e.end().wrapping_add_signed(shift);
            let id = self.tree(
                term,
                start,
                end,
                children,
                end.saturating_add(ahead.saturating_sub(o.end)),
            )?;
            self.sql_hashes.set(id, e.hash);
            self.wast
                .as_mut()
                .unwrap()
                .proxies
                .insert(id, (base_id + i, shift));
            ready.push(id);
        }
        Ok(ready[0])
    }

    pub(super) fn publish_wast_object(
        &self,
        id: usize,
        nodes: &mut Arena<Node>,
        ready: &mut Vec<usize>,
    ) -> Result<bool, ParseError> {
        let Some((c, &(i, shift))) = self
            .wast
            .as_ref()
            .and_then(|w| Some((w.cache, w.proxies.get(&id)?)))
        else {
            return Ok(false);
        };
        let (c, i) = c.resolve(i);
        let records = c.entries[i].records.clone();
        let base = nodes.len();
        if records.is_empty() {
            return Ok(true);
        }
        self.spend(records.len())?;
        nodes.share(&c.nodes, records.clone(), shift);
        let before = ready.len();
        let mut end = records.end;
        while end > records.start {
            ready.push(base + (end - 1 - records.start));
            end = c.first[end - 1];
        }
        ready[before..].reverse();
        Ok(true)
    }

    fn capture(
        self,
        root: usize,
        tree: &mut SyntaxTree,
        input: UnitView<'_>,
        complete: bool,
    ) -> Result<(), ParseError> {
        let n = tree.node_count();
        // Include traversal, copies of retained visits and exact input. Decline
        // optional evidence rather than borrowing from live work at a stage.
        let cost = n
            .saturating_mul(6)
            .saturating_add(self.objects.len().saturating_mul(5))
            .saturating_add(self.end);
        if self.unknown_packed_term {
            // A missing grammar row is observable, not optional reuse evidence.
            self.work.spend(self.end, cost)?;
        } else if !self.work.try_spend(cost) {
            return Ok(());
        }
        let mut objects: Vec<_> = self.objects.into_iter().map(Some).collect();
        let mut entries = Vec::<Entry>::new();
        let mut node_types = Vec::new();
        let mut mixed_types = false;
        let mut count = 0;
        let mut todo = vec![(root, 0, None::<usize>)];
        while let Some((id, depth, opened)) = todo.pop() {
            if let Some(i) = opened {
                let stop = entries.len();
                let (before, descendants) = entries.split_at_mut(i + 1);
                let e = &mut before[i];
                let Body::Tree { term, children, .. } = &mut Arc::get_mut(&mut e.object)
                    .expect("fresh physical Tree")
                    .data
                    .body
                else {
                    unreachable!()
                };
                count += usize::from(*term < self.named);
                let mut child = i + 1;
                for offset in children {
                    *offset = child - i;
                    child = descendants[child - i - 1].stop;
                }
                debug_assert_eq!(child, stop);
                e.stop = stop;
                e.records.end = count;
                continue;
            }
            if let Some((w, &(k, shift))) = self
                .wast
                .as_ref()
                .and_then(|w| Some((w, w.proxies.get(&id)?)))
            {
                let (cache, k) = w.cache.resolve(k);
                let old = &cache.entries[k];
                let base = entries.len();
                if let Some(current) = input.node_types {
                    let old_types = &cache.node_types[k..old.stop];
                    if !mixed_types {
                        let check = if cache.mixed_types {
                            old_types
                        } else {
                            &old_types[..1]
                        };
                        mixed_types = check
                            .iter()
                            .any(|row| !Arc::ptr_eq(row, current) && row.keys != current.keys);
                    }
                    node_types.extend_from_slice(old_types);
                }
                for v in &cache.entries[k..old.stop] {
                    entries.push(Entry {
                        depth: depth + (v.depth - old.depth),
                        start: v.start.wrapping_add_signed(shift),
                        stop: base + (v.stop - k),
                        records: count + (v.records.start - old.records.start)
                            ..count + (v.records.end - old.records.start),
                        ..v.clone()
                    });
                }
                count += old.records.len();
                continue;
            }
            let i = entries.len();
            let o = objects[id].take().expect("reachable fresh physical object");
            let base = count;
            match &o.body {
                Body::Tree { children, .. } => {
                    todo.push((id, depth, Some(i)));
                    todo.extend(children.iter().rev().map(|&c| (c, depth + 1, None)));
                }
                Body::Buffer(words) => {
                    count += words
                        .iter()
                        .filter(|r| usize::from(r[0]) < self.named)
                        .count();
                }
            }
            if let Some(types) = input.node_types {
                node_types.push(types.clone());
            }
            entries.push(Entry {
                depth,
                start: o.start,
                hash: match self.sql_hashes.source(id) {
                    Some(super::sql::HashSource::Hash(h)) => h,
                    _ => 0,
                },
                object: Arc::new(Stored {
                    data: o,
                    values: NodeValues::default(),
                }),
                stop: i + 1,
                records: base..count,
            });
        }
        if count != n {
            debug_assert!(!self.unknown_packed_term);
            return Ok(());
        }
        let mut preorder = 0;
        let packed_type_fault = self
            .packed_json_terms
            .filter(|_| self.unknown_packed_term)
            .and_then(|eof| {
                for e in &entries {
                    match &e.object().body {
                        Body::Tree { term, .. } => preorder += usize::from(*term < self.named),
                        Body::Buffer(words) => {
                            for &[term, from, to, _] in words {
                                if term >= eof {
                                    return Some((
                                        preorder,
                                        term,
                                        e.start + usize::from(from)..e.start + usize::from(to),
                                    ));
                                }
                                preorder += usize::from(usize::from(term) < self.named);
                            }
                        }
                    }
                }
                None
            });
        let mut first = Vec::with_capacity(n);
        let mut leaves = Vec::new();
        let mut errors = Vec::new();
        for i in 0..n {
            let node = tree.node_record(i).unwrap();
            if node.is_error() {
                errors.push(i);
            }
            first.push(node.children().next().map_or(i, |c| first[c.record_id()]));
            if node.children().len() == 0 && !node.is_error() && !node.range().is_empty() {
                leaves.push(node.range());
            }
        }
        let blocks = tree.nodes.freeze_at(
            entries
                .iter()
                .flat_map(|e| [e.records.start, e.records.end])
                .collect(),
        );
        let (units, holes) = input.capture(self.end);
        tree.wast = Some(Arc::new(Cache {
            entries,
            node_types,
            mixed_types,
            packed_type_fault,
            min_repeat: self.named,
            nodes: tree.nodes.prefix(blocks),
            first,
            errors,
            source: Provenance {
                names: tree.names.clone(),
                holes,
                doc_len: input.units.len(),
                leaves,
                input: units,
                complete,
            },
        }));
        Ok(())
    }
}

impl Sources {
    pub(crate) fn copy_native(
        &self,
        hit: &select::Hit,
        tree: &mut TreeBuilder,
        roots: &mut Roots,
        work: &Work,
    ) -> Result<(), ParseError> {
        // Keep a correct native fallback if a subsequent live error discards
        // the ordinary tape. Never put shared arena blocks in a live GLR tree.
        let shift = hit.shift;
        let (cache, id) = self.resolve(hit.id);
        let e = &cache.entries[id];
        let base = tree.nodes.len();
        let start = e.records.start;
        work.spend(
            e.start.wrapping_add_signed(shift),
            e.records.len().saturating_mul(4),
        )?;
        for i in e.records.clone() {
            let (n, s) = cache.nodes.view(i);
            let span = s.range(&n.range);
            tree.nodes.push(Node {
                term: n.term,
                packed: n.packed,
                range: span.start.wrapping_add_signed(shift)..span.end.wrapping_add_signed(shift),
                children: n
                    .children
                    .iter()
                    .map(|c| base + (c.wrapping_add_signed(s.ids) - start))
                    .collect(),
            });
        }
        let mut forest = Vec::new();
        let mut end = e.records.end;
        while end > start {
            forest.push(base + (end - 1 - start));
            end = cache.first[end - 1];
        }
        forest.reverse();
        if tree.physical_lookahead.is_some() {
            // Recovery can discard the tape. Keep one immutable root for the
            // shifted Tree, including an anonymous repeat with several roots.
            let term = e.term().expect("reused Tree");
            let node = if usize::from(term) >= cache.min_repeat {
                let node = tree.nodes.len();
                tree.nodes.push(Node {
                    term,
                    packed: false,
                    range: e.start.wrapping_add_signed(shift)..e.end().wrapping_add_signed(shift),
                    children: forest,
                });
                node
            } else {
                debug_assert_eq!(forest.len(), 1);
                forest[0]
            };
            tree.append(roots, node);
            work.push(hit.span.start, &mut tree.physical_reuse, (node, hit.id))?;
        } else {
            for n in forest {
                tree.append(roots, n);
            }
        }
        Ok(())
    }
}
