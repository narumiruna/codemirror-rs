use std::{ops::Range, sync::Arc};

use super::{
    ParseError, Parser,
    parse::{Work, incremental::CheckpointHistory},
};

mod arena;
pub(crate) mod cold;
pub(crate) mod go;
pub(super) mod json_recovery;
mod lezer_identity;
mod named_grafts;
pub(crate) use named_grafts::NamedGraft;
mod indent;
pub(crate) mod marker_tail;
pub(crate) mod sql;
mod stage;
mod winner_records;

use arena::Arena;
pub use cold::{
    ColdMountBoundary, ColdMountLookup,
    wast::{NodeValues, WastObject},
};

// Reserved internal record. Like repeat groups, it is removed by GLR compaction.
const LOOKAHEAD_BARRIER: u16 = u16::MAX;
const MIN_DEFERRED_REPEAT_CHILDREN: usize = 32;

#[derive(Clone, Debug)]
struct Node {
    term: u16,
    packed: bool,
    range: Range<usize>,
    children: Vec<usize>,
}

// Stacks share immutable nodes and root lists. A fork need not copy any of
// its output, and reductions cannot change the roots of another branch.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) struct Roots {
    tail: Option<usize>,
    pub(super) len: usize,
}

type Link = (usize, Option<usize>);

#[derive(Clone)]
pub(crate) struct DeferredChildren {
    node: usize,
    tail: usize,
    count: usize,
}

#[derive(Clone, Copy)]
pub(super) struct OutputPrefix {
    nodes: usize,
    links: usize,
}

#[derive(Clone, Default)]
pub(super) struct TreeBuilder {
    nodes: Arena<Node>,
    links: Arena<Link>,
    records_repeats: bool,
    // The arena omits a physical record (a marker, token, or reused tree).
    pub(crate) incomplete_records: bool,
    defer_named_below: usize,
    defer_repeats: Range<usize>,
    deferred: Vec<DeferredChildren>,
    // Live Tree ID and cache entry of each accepted XML reuse record.
    physical_reuse: Vec<(usize, usize)>,
    // (live barrier, previous lookahead, new lookahead) on tracked XML units.
    pub(crate) physical_lookahead: Option<Vec<(usize, usize, usize, bool)>>,
    // Empty named reductions whose physical record includes the preceding lookahead.
    pub(crate) empty_after_lookahead: Vec<usize>,
    pub(crate) indent: Option<indent::IndentMarkers>,
    pub(crate) track_local_markers: bool,
    pub(crate) last_local_marker: Option<marker_tail::MarkerKind>,
    // SQL reuse receipts, indexed by live proxy node ID (not source span).
    sql_records: Vec<(usize, sql::Receipt)>,
}

impl TreeBuilder {
    pub(super) fn for_glr(recover: bool, defer_named_below: usize) -> Self {
        Self {
            records_repeats: recover,
            defer_named_below,
            defer_repeats: if defer_named_below == 0 {
                0..0
            } else {
                defer_named_below..usize::from(LOOKAHEAD_BARRIER)
            },
            ..Self::default()
        }
    }

    pub(super) fn for_wast_recovery(repeat: u16) -> Self {
        Self {
            defer_repeats: usize::from(repeat)..usize::from(repeat) + 1,
            ..Self::for_glr(true, 0)
        }
    }

    pub(super) fn records_repeats(&self) -> bool {
        self.records_repeats
    }

    pub(super) fn checkpoint(&mut self) -> OutputPrefix {
        OutputPrefix {
            nodes: self.nodes.freeze(),
            links: self.links.freeze(),
        }
    }

    pub(super) fn resume(tree: &SyntaxTree, prefix: OutputPrefix) -> Self {
        let output = tree.incremental.as_ref().expect("tree has checkpoints");
        Self {
            nodes: output
                .prefix_nodes
                .as_deref()
                .unwrap_or(&tree.nodes)
                .prefix(prefix.nodes),
            links: output.links.prefix(prefix.links),
            ..Self::default()
        }
    }

    pub(super) fn into_prefix_seed(self, history: CheckpointHistory) -> IncrementalOutput {
        IncrementalOutput {
            history,
            prefix_nodes: Some(Box::new(self.nodes.without_tail())),
            links: self.links.without_tail(),
        }
    }

    pub(super) fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub(super) fn freeze_subtrees(&mut self) {
        self.nodes.freeze();
    }

    pub(super) fn graft(
        &mut self,
        roots: &mut Roots,
        old: &SyntaxTree,
        nodes: Range<usize>,
        position_shift: isize,
    ) {
        self.incomplete_records = true;
        self.nodes.share(&old.nodes, nodes, position_shift);
        self.append(roots, self.nodes.len() - 1);
    }

    // All the named records made by this section must leave exactly one
    // output root above the original roots, with no skipped siblings.
    pub(super) fn closes_subtree(
        &self,
        roots: Roots,
        prefix: Roots,
        term: u16,
        range: Range<usize>,
    ) -> bool {
        let mut remaining = roots;
        roots.len == prefix.len + 1
            && self.pop(&mut remaining) == Some(self.nodes.len() - 1)
            && remaining.tail == prefix.tail
            && self.nodes[self.nodes.len() - 1].term == term
            && self.nodes[self.nodes.len() - 1].range == range
    }

    pub(super) fn last_root(&self, roots: Roots) -> Option<usize> {
        roots.tail.map(|link| self.links[link].0)
    }

    pub(super) fn single_root_above(&self, mut roots: Roots, prefix: Roots) -> Option<usize> {
        let node = self.pop(&mut roots)?;
        (roots == prefix).then_some(node)
    }

    pub(super) fn is_record(&self, node: usize, term: u16, range: Range<usize>) -> bool {
        let record = &self.nodes[node];
        record.term == term && record.range == range
    }

    pub(super) fn node_end(&self, id: usize) -> usize {
        let (node, shift) = self.nodes.view(id);
        node.range.end.wrapping_add_signed(shift.bytes)
    }

    pub(super) fn copy_within_budget(&self, limit: usize) -> Option<(Self, usize)> {
        let mut remaining = limit.checked_sub(
            self.nodes.len()
                + self.links.len()
                + self.deferred.len()
                + self.sql_records.len()
                + self.physical_reuse.len()
                + self.empty_after_lookahead.len()
                + self.indent.as_ref().map_or(0, |m| m.changes.len())
                + self.physical_lookahead.as_ref().map_or(0, Vec::len),
        )?;
        for node in 0..self.nodes.len() {
            remaining = remaining.checked_sub(self.nodes[node].children.len())?;
        }
        Some((self.clone(), remaining))
    }

    fn append(&mut self, roots: &mut Roots, node: usize) {
        let link = self.links.len();
        self.links.push((node, roots.tail));
        roots.tail = Some(link);
        roots.len += 1;
    }

    fn pop(&self, roots: &mut Roots) -> Option<usize> {
        let (node, prev) = self.links[roots.tail?];
        roots.tail = prev;
        roots.len -= 1;
        Some(node)
    }

    pub(super) fn leaf(&mut self, roots: &mut Roots, term: u16, range: Range<usize>) {
        self.append(roots, self.nodes.len());
        self.nodes.push(Node {
            term,
            packed: false,
            range,
            children: Vec::new(),
        });
    }

    pub(super) fn observe_lookahead(
        &mut self,
        roots: &mut Roots,
        pos: usize,
        previous: usize,
        end: usize,
        tail: &mut marker_tail::MarkerTail,
        work: &Work,
    ) -> Result<(), ParseError> {
        let last = self.last_root(*roots);
        let follows_lookahead = last.is_some_and(|id| self.nodes[id].term == LOOKAHEAD_BARRIER);
        let emit = !self.track_local_markers
            || tail.record(
                self,
                *roots,
                marker_tail::MarkerKind::Lookahead,
                previous,
                pos,
            );
        if let Some(markers) = &mut self.physical_lookahead
            && (!follows_lookahead || self.track_local_markers)
        {
            work.push(pos, markers, (self.nodes.len(), previous, end, emit))?;
            self.leaf(roots, LOOKAHEAD_BARRIER, pos..pos);
        } else {
            self.lookahead_barrier(roots, pos);
        }
        Ok(())
    }

    pub(super) fn lookahead_barrier(&mut self, roots: &mut Roots, pos: usize) {
        self.incomplete_records = true;
        if roots
            .tail
            .is_none_or(|link| self.nodes[self.links[link].0].term != LOOKAHEAD_BARRIER)
        {
            self.leaf(roots, LOOKAHEAD_BARRIER, pos..pos);
        }
    }

    pub(super) fn error(
        &mut self,
        roots: &mut Roots,
        frame_base: usize,
        mut range: Range<usize>,
        deleted: Option<u16>,
    ) {
        if let Some(term) = deleted {
            let base = roots.len;
            self.leaf(roots, term, range.clone());
            self.wrap(roots, base, 0, range);
            return;
        }
        if roots.len > frame_base {
            let (last, _) = self.links[roots.tail.expect("nonempty roots")];
            let node = &self.nodes[last];
            if node.term == 0 {
                if range.is_empty() {
                    return;
                }
                if node.range.end == range.start {
                    range.start = node.range.start;
                    // An error can have one child: the named token it deleted.
                    let children = node.children.clone();
                    self.pop(roots);
                    self.append(roots, self.nodes.len());
                    self.nodes.push(Node {
                        term: 0,
                        packed: false,
                        range,
                        children,
                    });
                    return;
                }
            }
        }
        self.leaf(roots, 0, range);
    }

    pub(super) fn reduce(
        &mut self,
        roots: &mut Roots,
        base: Roots,
        term: u16,
        range: Range<usize>,
        pos: usize,
        work: &Work,
    ) -> Result<(), ParseError> {
        let count = roots.len - base.len;
        // Recovery trials can wrap the same wide list of deleted tokens
        // at successive positions. Do not copy it into each discarded trial.
        let defer = (term != 0 && usize::from(term) < self.defer_named_below && count > 1)
            || (self.defer_repeats.contains(&usize::from(term))
                && count >= MIN_DEFERRED_REPEAT_CHILDREN);
        if defer {
            let tail = roots.tail.expect("nonempty roots");
            if self.node_end(self.links[tail].0) <= range.end {
                // The tail has no skipped record to move. The frame's saved
                // prefix is immutable. Keep the suffix without copying it.
                // Materialize it only if this node is in the selected tree.
                work.spend(pos, 1)?;
                self.deferred.push(DeferredChildren {
                    node: self.nodes.len(),
                    tail,
                    count,
                });
                *roots = base;
                self.leaf(roots, term, range);
                return Ok(());
            }
        }
        work.spend(pos, count)?;
        self.wrap(roots, base.len, term, range);
        Ok(())
    }

    fn wrap(&mut self, roots: &mut Roots, base: usize, term: u16, range: Range<usize>) {
        let mut trailing = Vec::new();
        let mut children = Vec::new();
        while roots.len > base {
            let node = self.pop(roots).expect("root above base");
            // Leave trailing skipped nodes outside the new node.
            if children.is_empty() && self.node_end(node) > range.end {
                trailing.push(node);
            } else {
                children.push(node);
            }
        }
        // A lookahead record alone does not make a reduction sink. If there
        // are skipped nodes to move, keep the barrier in their record order.
        if trailing
            .iter()
            .all(|&node| self.nodes[node].term == LOOKAHEAD_BARRIER)
        {
            if self.physical_lookahead.is_some() {
                // The pin appends when only a marker would move. Keep that
                // marker inside the reduction for the winning tape.
                children.splice(0..0, trailing.drain(..));
            } else {
                trailing.clear();
            }
        }
        children.reverse();
        self.append(roots, self.nodes.len());
        self.nodes.push(Node {
            term,
            packed: false,
            range,
            children,
        });
        for node in trailing.into_iter().rev() {
            self.append(roots, node);
        }
    }

    pub(super) fn finish(
        mut self,
        parser: &Parser,
        roots: Roots,
        end: usize,
        history: Option<CheckpointHistory>,
    ) -> SyntaxTree {
        self.finish_root(parser, roots, end);
        debug_assert!(self.deferred.is_empty());
        self.into_tree(parser, history)
    }

    pub(super) fn finish_glr(
        mut self,
        parser: &Parser,
        roots: Roots,
        end: usize,
        work: &Work,
        closures: &mut [json_recovery::Closure],
    ) -> Result<SyntaxTree, ParseError> {
        self.finish_root(parser, roots, end);
        self.compact_glr_output(parser.names.len(), end, work, closures)?;
        Ok(self.into_tree(parser, None))
    }

    fn finish_root(&mut self, parser: &Parser, mut roots: Roots, end: usize) {
        let mut children = Vec::with_capacity(roots.len);
        while let Some(node) = self.pop(&mut roots) {
            children.push(node);
        }
        children.reverse();
        self.nodes.push(Node {
            term: parser.top_rule[1],
            packed: false,
            range: 0..end,
            children,
        });
    }

    fn into_tree(self, parser: &Parser, history: Option<CheckpointHistory>) -> SyntaxTree {
        SyntaxTree {
            names: Arc::clone(&parser.names),
            nodes: self.nodes,
            cold_layout: None,
            wast: None,
            json_recovery: None,
            go_byte_ranges: None,
            incremental: history.map(|history| IncrementalOutput {
                history,
                prefix_nodes: None,
                links: self.links.without_tail(),
            }),
        }
    }
}

#[derive(Debug)]
pub(super) struct IncrementalOutput {
    history: CheckpointHistory,
    // A recovered tree publishes different nodes. Its checkpoints refer only
    // to these frozen strict LR records, never to the recovery arena.
    prefix_nodes: Option<Box<Arena<Node>>>,
    links: Arena<Link>,
}

/// An owned syntax tree. It does not borrow the parser or the input text.
#[derive(Debug)]
pub struct SyntaxTree {
    names: Arc<[Box<str>]>,
    nodes: Arena<Node>,
    incremental: Option<IncrementalOutput>,
    cold_layout: Option<Box<cold::Layout>>,
    pub(crate) wast: Option<Arc<cold::wast::Cache>>,
    json_recovery: Option<Box<json_recovery::Witnesses>>,
    go_byte_ranges: Option<Box<[Range<usize>]>>,
}

impl TreeBuilder {
    fn compact_glr_output(
        &mut self,
        named: usize,
        end: usize,
        work: &Work,
        closures: &mut [json_recovery::Closure],
    ) -> Result<(), ParseError> {
        let mut deferred = self.deferred.iter().rev().peekable();
        let links = &self.links;
        let nodes = self.nodes.unshared();
        work.spend(end, nodes.len())?;
        let mut ids = vec![usize::MAX; nodes.len()];
        *ids.last_mut().expect("root node") = 0;
        let mut pending = Vec::new();
        // Every child was added before its parent. Remove lookahead barriers
        // and flatten repeat groups once, without recursing on deep lists.
        for id in (0..nodes.len()).rev() {
            let span = deferred.next_if(|span| span.node == id);
            if ids[id] == usize::MAX {
                continue;
            }
            if let Some(span) = span {
                materialize(links, span, &mut nodes[id].children, end, work)?;
            }
            let children = &nodes[id].children;
            work.spend(end, children.len())?;
            if children
                .iter()
                .any(|&child| usize::from(nodes[child].term) >= named)
            {
                pending.extend(children.iter().rev().copied());
                let mut children = std::mem::take(&mut nodes[id].children);
                children.clear();
                while let Some(child) = pending.pop() {
                    let node = &nodes[child];
                    if usize::from(node.term) >= named {
                        if self.defer_repeats.contains(&usize::from(node.term))
                            && node.children.is_empty()
                            && let Some(span) =
                                DeferredChildren::find(&self.deferred, child, end, work)?
                        {
                            pending.extend(span.reverse_children(links, end, work)?);
                        } else {
                            work.spend(end, node.children.len())?;
                            pending.extend(node.children.iter().rev().copied());
                        }
                    } else {
                        children.push(child);
                        ids[child] = 0;
                    }
                }
                nodes[id].children = children;
            } else {
                for &child in children {
                    ids[child] = 0;
                }
            }
        }
        let (mut old_id, mut new_id) = (0, 0);
        nodes.retain_mut(|node| {
            let id = old_id;
            old_id += 1;
            if ids[id] == usize::MAX {
                return false;
            }
            for child in &mut node.children {
                *child = ids[*child];
            }
            ids[id] = new_id;
            new_id += 1;
            true
        });
        // A closure follows its exact named node, not its range or arena
        // neighbors. Unreachable records (including losing trial output)
        // have no new ID. This also checks the two actual shifted leaves.
        for closure in closures {
            closure.remap(&ids, work);
        }
        nodes.shrink_to_fit();
        Ok(())
    }
}

impl DeferredChildren {
    fn find<'a>(
        spans: &'a [Self],
        node: usize,
        pos: usize,
        work: &Work,
    ) -> Result<Option<&'a Self>, ParseError> {
        let Some((first, last)) = spans.first().zip(spans.last()) else {
            return Ok(None);
        };
        if !(first.node..=last.node).contains(&node) {
            return Ok(None);
        }
        // The spans are in node order. Charge the maximum comparisons in
        // the binary search before reading the list.
        work.spend(pos, spans.len().ilog2() as usize + 2)?;
        Ok(spans
            .binary_search_by_key(&node, |span| span.node)
            .ok()
            .map(|index| &spans[index]))
    }

    fn reverse_children<'a>(
        &self,
        links: &'a Arena<Link>,
        pos: usize,
        work: &Work,
    ) -> Result<impl ExactSizeIterator<Item = usize> + 'a, ParseError> {
        work.spend(pos, self.count)?;
        let mut tail = Some(self.tail);
        Ok((0..self.count).map(move |_| {
            let (child, prev) = links[tail.expect("child link in deferred suffix")];
            tail = prev;
            child
        }))
    }
}

fn materialize(
    links: &Arena<Link>,
    span: &DeferredChildren,
    children: &mut Vec<usize>,
    pos: usize,
    work: &Work,
) -> Result<(), ParseError> {
    let children_in_reverse = span.reverse_children(links, pos, work)?;
    children.reserve_exact(children_in_reverse.len());
    children.extend(children_in_reverse);
    children.reverse();
    Ok(())
}

impl SyntaxTree {
    pub(super) fn with_structural_history(mut self, history: Option<CheckpointHistory>) -> Self {
        if let Some(history) = history {
            self.nodes.freeze();
            self.incremental = Some(IncrementalOutput {
                history,
                prefix_nodes: None,
                links: Arena::default(),
            });
        }
        self
    }

    pub(super) fn with_packed_prefix_seed(mut self, seed: IncrementalOutput) -> Self {
        self.nodes.freeze();
        self.with_prefix_seed(Some(seed))
    }

    pub(super) fn with_prefix_seed(mut self, seed: Option<IncrementalOutput>) -> Self {
        debug_assert!(self.incremental.is_none());
        self.incremental = seed;
        self
    }

    /// Check whether the tree retains checkpoints or structural evidence.
    /// A staged JSON closure is evidence only; it does not enable reuse.
    pub fn has_incremental_state(&self) -> bool {
        self.incremental.is_some() || self.json_recovery.is_some()
    }

    pub(super) fn checkpoint_history(&self) -> Option<&CheckpointHistory> {
        self.incremental.as_ref().map(|output| &output.history)
    }

    /// Check the parser's grammar identity without comparing names or node properties.
    #[doc(hidden)]
    pub fn belongs_to(&self, parser: &Parser) -> bool {
        Arc::ptr_eq(&self.names, &parser.names)
    }

    // Move a preceding sibling to the front of the child list of its chosen
    // destination. The destination must be the next sibling or a descendant
    // of that sibling. This changes links, not byte ranges or node records.
    #[doc(hidden)]
    pub fn move_preceding_children(
        &mut self,
        mut destination: impl for<'a> FnMut(SyntaxNode<'a>, SyntaxNode<'a>) -> Option<SyntaxNode<'a>>,
    ) {
        assert!(
            self.incremental.is_none()
                && self.go_byte_ranges.is_none()
                && !self.has_json_recovery_candidate()
                && !self.reused_json_recovery(),
            "cached parse records are immutable"
        );
        self.discard_staged_json_closure();
        self.json_recovery = None;
        self.cold_layout = None;
        self.wast = None;
        // The parser adds each parent after its children. Edit each child
        // list in place, after all its subtrees have been processed.
        for parent in 0..self.nodes.len() {
            let count = self.nodes[parent].children.len();
            let mut kept = 0;
            for read in 0..count {
                let child = self.nodes[parent].children[read];
                if kept > 0 {
                    let previous = self.nodes[parent].children[kept - 1];
                    let node = |id| SyntaxNode { tree: self, id };
                    let target = destination(node(previous), node(child)).map(|node| node.id);
                    if let Some(target) = target {
                        self.nodes.unshared()[target].children.insert(0, previous);
                        kept -= 1;
                    }
                }
                if kept != read {
                    self.nodes.unshared()[parent].children[kept] = child;
                }
                kept += 1;
            }
            if kept < count {
                self.nodes.unshared()[parent].children.truncate(kept);
            }
        }
    }

    #[doc(hidden)]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub(super) fn node_record(&self, id: usize) -> Option<SyntaxNode<'_>> {
        (id < self.nodes.len()).then_some(SyntaxNode { tree: self, id })
    }

    /// The root covers the entire input, including skipped text.
    pub fn root(&self) -> SyntaxNode<'_> {
        SyntaxNode {
            tree: self,
            id: self.nodes.len() - 1,
        }
    }
}

/// A node in a [`SyntaxTree`].
#[derive(Clone, Copy, Debug)]
pub struct SyntaxNode<'a> {
    tree: &'a SyntaxTree,
    id: usize,
}

impl<'a> SyntaxNode<'a> {
    /// Index in this publication, not the identity of a shared record.
    #[doc(hidden)]
    pub fn record_id(self) -> usize {
        self.id
    }

    /// Test whether both nodes belong to the same syntax snapshot.
    pub fn same_tree(self, other: Self) -> bool {
        std::ptr::eq(self.tree, other.tree)
    }

    /// The grammar-local node ID.
    pub fn term(self) -> u16 {
        self.tree.nodes[self.id].term
    }

    pub fn name(self) -> &'a str {
        &self.tree.names[usize::from(self.term())]
    }

    /// Whether this node has the reserved Lezer error term (0).
    pub fn is_error(self) -> bool {
        self.term() == 0
    }

    /// Whether this node was published from a pinned cold tree buffer.
    #[doc(hidden)]
    pub fn is_packed(self) -> bool {
        self.tree.nodes[self.id].packed
    }

    /// A range in the parser's input coordinates.
    pub fn range(self) -> Range<usize> {
        if let Some(ranges) = &self.tree.go_byte_ranges {
            return ranges[self.id].clone();
        }
        let (node, shift) = self.tree.nodes.view(self.id);
        shift.range(&node.range)
    }

    /// The direct children in source order, including named skipped nodes.
    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        let (node, shift) = self.tree.nodes.view(self.id);
        node.children.iter().map(move |&id| Self {
            id: id.wrapping_add_signed(shift.ids),
            ..self
        })
    }

    /// Check whether two nodes refer to the same immutable output record.
    /// Shared records can have different ranges in different trees.
    #[doc(hidden)]
    pub fn shares_record(self, other: Self) -> bool {
        std::ptr::eq(&self.tree.nodes[self.id], &other.tree.nodes[other.id])
    }
}
