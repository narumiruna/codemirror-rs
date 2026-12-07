//! Project cold mount anchors onto the tree used by
//! `enter(ExcludeBuffers | EnterBracketed)`.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use super::{Body, Object, Packed, SyntaxTree, WORDS};
use crate::SyntaxNode;

const MAX_ENTRIES: usize = 16_384;
const MAX_PROJECTION_WORK: usize = 1 << 20;

#[derive(Debug)]
pub(in crate::tree) struct Layout {
    pub(super) objects: Vec<Object>,
    pub(super) root: usize,
    pub(super) named: usize,
    pub(super) sql_hashes: super::sql::Hashes,
}

#[derive(Clone, Copy)]
enum Place {
    Object(usize),
    Row(usize, usize),
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Tree,
    Anonymous,
    OtherTree,
    Packed,
    Mount(usize),
}

#[derive(Debug)]
struct Entry {
    span: Range<usize>,
    stop: usize,
    kind: Kind,
}

#[derive(Default)]
struct Targets {
    path: HashSet<usize>,
    visible: HashMap<usize, usize>,
    packed: HashMap<usize, Vec<(usize, usize)>>,
}

/// Boundary rules for a mount in the retained topology.
#[doc(hidden)]
pub enum ColdMountBoundary {
    Replace {
        bracketed: bool,
    },
    Overlay {
        range: Range<usize>,
        bracketed: bool,
    },
}

/// Physical topology for mount selection and optional rebased forward lookup.
#[doc(hidden)]
#[derive(Debug)]
pub struct ColdMountLookup {
    entries: Vec<Entry>,
    packed_blockers: bool,
}

impl SyntaxTree {
    #[doc(hidden)]
    pub fn cold_mount_lookup(&self, anchors: &[SyntaxNode<'_>]) -> Option<ColdMountLookup> {
        self.make_mount_lookup(anchors, anchors.len(), false)
    }

    #[doc(hidden)]
    pub fn cold_mount_lookup_with_after(
        &self,
        anchors: &[SyntaxNode<'_>],
    ) -> Option<ColdMountLookup> {
        self.make_mount_lookup(anchors, anchors.len(), true)
    }

    #[doc(hidden)]
    pub fn cold_mount_lookup_in_phases(
        &self,
        anchors: &[SyntaxNode<'_>],
        second_phase: usize,
    ) -> Option<ColdMountLookup> {
        self.make_mount_lookup(anchors, second_phase, false)
    }

    fn make_mount_lookup(
        &self,
        anchors: &[SyntaxNode<'_>],
        second_phase: usize,
        packed_blockers: bool,
    ) -> Option<ColdMountLookup> {
        if anchors.is_empty() || anchors.len() > MAX_ENTRIES || second_phase > anchors.len() {
            return None;
        }
        let root = self.root();
        let mut ids = HashMap::new();
        for (index, &anchor) in anchors.iter().enumerate() {
            if !anchor.same_tree(root)
                || anchor.id == root.id
                || ids.insert(anchor.id, index).is_some()
            {
                return None;
            }
        }
        let layout = self.cold_layout.as_deref()?;
        let targets = layout.targets(ids)?;
        layout.materialize(&targets, second_phase, packed_blockers)
    }

    /// Resolve inside the cold tree without entering mounts. The caller has
    /// checked that the root holds the position at this side.
    #[doc(hidden)]
    pub fn cold_name_at(&self, pos: usize, side: f64) -> Option<&str> {
        let layout = self.cold_layout.as_deref()?;
        let mut at = Place::Object(layout.root);
        while let Some(next) = layout.enter(at, pos, side) {
            at = next;
        }
        self.names.get(layout.term(at)?).map(Box::as_ref)
    }

    #[doc(hidden)]
    pub fn discard_cold_layout(&mut self) {
        self.cold_layout = None;
    }
}

impl ColdMountLookup {
    #[doc(hidden)]
    pub fn find(
        &self,
        pos: usize,
        side: f64,
        offset: usize,
        boundary_at: impl Fn(usize) -> ColdMountBoundary,
    ) -> Option<usize> {
        let mut i = 1; // The top-node lookup starts in the root without testing its range.
        let mut limit = self.entries.len();
        while i < limit {
            let node = &self.entries[i];
            let origin = offset + node.span.start;
            let end = offset + node.span.end;
            let mount = match node.kind {
                Kind::Mount(id) => Some(boundary_at(id)),
                _ => None,
            };
            let bracketed_body =
                matches!(&mount, Some(ColdMountBoundary::Replace { bracketed: true }))
                    && origin <= pos
                    && pos <= end;
            if bracketed_body || matches_side(&(origin..end), pos, side) {
                match node.kind {
                    Kind::OtherTree => return None,
                    Kind::Packed => (),
                    Kind::Tree => {
                        // Named children become the start of the next enter.
                        limit = node.stop;
                        i += 1;
                        continue;
                    }
                    Kind::Anonymous => {
                        // An anonymous child can fall back to its siblings.
                        i += 1;
                        continue;
                    }
                    Kind::Mount(id) => {
                        return match mount.expect("mount descriptor") {
                            ColdMountBoundary::Replace { .. } => Some(id),
                            ColdMountBoundary::Overlay { range, bracketed } => {
                                let from = offset + range.start;
                                let to = offset + range.end;
                                ((from < pos || (bracketed || side > 0.0) && from == pos)
                                    && (pos < to || (bracketed || side < 0.0) && to == pos))
                                    .then_some(id)
                            }
                        };
                    }
                }
            }
            i = node.stop;
        }
        None
    }

    /// Resolve selector 2 after the rebased position has left a replacement.
    /// The inner option is empty when the exact lookup ends in the host.
    #[doc(hidden)]
    pub fn resolve_after(
        &self,
        origin: usize,
        pos: usize,
        is_overlay: impl Fn(usize) -> bool,
    ) -> Option<Option<usize>> {
        if !self.packed_blockers {
            return None;
        }
        let from = self
            .entries
            .iter()
            .position(|node| matches!(node.kind, Kind::Mount(id) if id == origin))?;
        let Some(start) = (0..from).rev().find(|&i| {
            let node = &self.entries[i];
            matches!(node.kind, Kind::Tree) && node.stop > from && node.span.contains(&pos)
        }) else {
            return Some(None);
        };
        let mut i = start + 1;
        let mut stop = self.entries[start].stop;
        while i < stop {
            let node = &self.entries[i];
            if pos >= node.span.end {
                i = node.stop;
                continue;
            }
            match node.kind {
                Kind::Mount(id) => return Some((!is_overlay(id)).then_some(id)),
                Kind::OtherTree | Kind::Packed => return Some(None),
                Kind::Tree => stop = node.stop,
                Kind::Anonymous => (),
            }
            i += 1;
        }
        Some(None)
    }
}

fn matches_side(span: &Range<usize>, pos: usize, side: f64) -> bool {
    match side {
        -2.0 => span.start < pos,
        -1.0 => span.start < pos && pos <= span.end,
        0.0 => span.start < pos && pos < span.end,
        1.0 => span.start <= pos && pos < span.end,
        2.0 => pos < span.end,
        4.0 => true,
        _ => false,
    }
}

impl Layout {
    fn enter(&self, place: Place, pos: usize, side: f64) -> Option<Place> {
        let find_packed = |buffer: usize, mut row: usize, end: usize, first: bool| {
            let mut found = None;
            while row < end {
                if matches_side(&self.row_span(buffer, row), pos, side) {
                    found = Some(Place::Row(buffer, row));
                    if first {
                        break;
                    }
                }
                row = self.row_stop(buffer, row);
            }
            found
        };
        let object = match place {
            Place::Row(buffer, row) => {
                // Inside a buffer, Lezer reverses nonpositive lookups.
                return find_packed(buffer, row + 1, self.row_stop(buffer, row), side > 0.0);
            }
            Place::Object(id) => &self.objects[id],
        };
        let Body::Tree { children, .. } = &object.body else {
            return None;
        };
        let mut pending = vec![children.iter()];
        while let Some(children) = pending.last_mut() {
            let Some(&id) = children.next() else {
                pending.pop();
                continue;
            };
            let object = &self.objects[id];
            if !matches_side(&(object.start..object.end), pos, side) {
                continue;
            }
            match &object.body {
                Body::Tree { term, .. } if *term < self.named => return Some(Place::Object(id)),
                Body::Tree { children, .. } => pending.push(children.iter()),
                Body::Buffer(rows) => {
                    // Entry from an explicit tree scans the buffer forward.
                    if let Some(node) = find_packed(id, 0, rows.len(), true) {
                        return Some(node);
                    }
                }
            }
        }
        None
    }

    fn buffer(&self, id: usize) -> &[Packed] {
        let Body::Buffer(data) = &self.objects[id].body else {
            unreachable!()
        };
        data
    }

    fn row_span(&self, id: usize, row: usize) -> Range<usize> {
        let [_, start, end, _] = self.buffer(id)[row];
        let base = self.objects[id].start;
        base + usize::from(start)..base + usize::from(end)
    }

    fn row_stop(&self, id: usize, row: usize) -> usize {
        usize::from(self.buffer(id)[row][3]) / WORDS
    }

    fn term(&self, place: Place) -> Option<usize> {
        match place {
            Place::Object(id) => match self.objects[id].body {
                Body::Tree { term, .. } => Some(term),
                Body::Buffer(_) => None,
            },
            Place::Row(id, row) => Some(usize::from(self.buffer(id)[row][0])),
        }
    }

    fn next_child(&self, place: Place, next: &mut usize) -> Option<Place> {
        let (id, end) = match place {
            Place::Object(id) => match &self.objects[id].body {
                Body::Tree { children, .. } => {
                    let child = *children.get(*next)?;
                    *next += 1;
                    return Some(Place::Object(child));
                }
                Body::Buffer(data) => (id, data.len()),
            },
            Place::Row(id, row) => (id, self.row_stop(id, row)),
        };
        if *next == end {
            return None;
        }
        let child = Place::Row(id, *next);
        *next = self.row_stop(id, *next);
        Some(child)
    }

    fn targets(&self, mut ids: HashMap<usize, usize>) -> Option<Targets> {
        let frame = |place| {
            (
                place,
                match place {
                    Place::Row(_, row) => row + 1,
                    _ => 0,
                },
            )
        };
        let mut stack = vec![frame(Place::Object(self.root))];
        let mut targets = Targets::default();
        let mut id = 0;
        while let Some(&mut (at, ref mut next)) = stack.last_mut() {
            if let Some(child) = self.next_child(at, next) {
                stack.push(frame(child));
                continue;
            }
            if self.term(at).is_some_and(|term| term < self.named) {
                // Match the publisher's postorder arena IDs, not term and range.
                if let Some(mount) = ids.remove(&id) {
                    match at {
                        Place::Object(object) => {
                            if targets.path.contains(&object) {
                                return None;
                            }
                            targets.visible.insert(object, mount);
                        }
                        Place::Row(object, row) => {
                            targets.packed.entry(object).or_default().push((row, mount));
                        }
                    };
                    for &(place, _) in stack.iter().rev() {
                        if let Place::Object(object) = place {
                            if !targets.path.insert(object) {
                                break;
                            }
                            if targets.path.len() > MAX_ENTRIES {
                                return None;
                            }
                        }
                    }
                    if ids.is_empty() {
                        break;
                    }
                }
                id += 1;
            }
            stack.pop();
        }
        if !ids.is_empty() {
            return None;
        }
        for (&object, rows) in &mut targets.packed {
            rows.sort_unstable_by_key(|&(row, _)| row);
            if rows
                .windows(2)
                .any(|pair| self.row_stop(object, pair[0].0) > pair[1].0)
            {
                return None;
            }
        }
        Some(targets)
    }

    fn sliced_span(&self, buffer: usize, from: usize, to: usize) -> Option<Range<usize>> {
        let data = self.buffer(buffer);
        let start = data[from][1];
        let mut end = start;
        for &[_, from, to, _] in &data[from..to] {
            if from < start || to < start {
                // A wrapped slice offset cannot use original row spans.
                return None;
            }
            end = end.max(to);
        }
        let origin = self.objects[buffer].start;
        Some(origin + usize::from(start)..origin + usize::from(end))
    }

    fn packed_after_end(&self, buffer: usize, mut from: usize, to: usize) -> usize {
        let mut end = 0;
        while from < to {
            end = end.max(self.row_span(buffer, from).end);
            from = self.row_stop(buffer, from);
        }
        end
    }

    fn materialize(
        &self,
        targets: &Targets,
        second_phase: usize,
        packed_blockers: bool,
    ) -> Option<ColdMountLookup> {
        struct Sequence<'a> {
            buffer: usize,
            from: usize,
            to: usize,
            anchors: &'a [(usize, usize)],
        }
        enum Visit<'a> {
            Object(usize),
            Buffer(Range<usize>, Sequence<'a>),
            Sequence(Sequence<'a>),
            Row(Sequence<'a>),
            Close(usize),
        }
        fn push_slice<'a>(
            layout: &Layout,
            stack: &mut Vec<Visit<'a>>,
            sequence: Sequence<'a>,
            work: &mut usize,
            packed_blockers: bool,
        ) -> Option<()> {
            if sequence.from < sequence.to && (!sequence.anchors.is_empty() || packed_blockers) {
                // Later anchors can promote either retained slice.
                *work += sequence.to - sequence.from;
                if *work > MAX_PROJECTION_WORK {
                    return None;
                }
                stack.push(Visit::Buffer(
                    layout.sliced_span(sequence.buffer, sequence.from, sequence.to)?,
                    sequence,
                ));
            }
            Some(())
        }
        let mut stack = vec![Visit::Object(self.root)];
        let mut entries: Vec<Entry> = Vec::new();
        let mut projection_work = 0;
        while let Some(visit) = stack.pop() {
            let (span, kind) = match visit {
                Visit::Close(index) => {
                    entries[index].stop = entries.len();
                    continue;
                }
                Visit::Object(id) => {
                    let object = &self.objects[id];
                    let span = object.start..object.end;
                    let kind = match &object.body {
                        Body::Tree { .. } if targets.visible.contains_key(&id) => {
                            Kind::Mount(targets.visible[&id])
                        }
                        Body::Tree { term, .. }
                            if *term < self.named && !targets.path.contains(&id) =>
                        {
                            Kind::OtherTree
                        }
                        Body::Tree { term, children, .. } => {
                            if stack.len().saturating_add(children.len()) >= MAX_ENTRIES {
                                return None;
                            }
                            stack.push(Visit::Close(entries.len()));
                            stack.extend(children.iter().rev().map(|&child| Visit::Object(child)));
                            if *term < self.named {
                                Kind::Tree
                            } else {
                                Kind::Anonymous
                            }
                        }
                        Body::Buffer(data) => {
                            let Some(anchors) = targets.packed.get(&id) else {
                                if packed_blockers {
                                    projection_work += data.len();
                                    if projection_work > MAX_PROJECTION_WORK
                                        || entries.len() == MAX_ENTRIES
                                    {
                                        return None;
                                    }
                                    let end =
                                        object.end.min(self.packed_after_end(id, 0, data.len()));
                                    entries.push(Entry {
                                        span: object.start..end,
                                        stop: entries.len() + 1,
                                        kind: Kind::Packed,
                                    });
                                }
                                continue;
                            };
                            stack.push(Visit::Close(entries.len()));
                            stack.push(Visit::Sequence(Sequence {
                                buffer: id,
                                from: 0,
                                to: data.len(),
                                anchors,
                            }));
                            Kind::Anonymous
                        }
                    };
                    (span, kind)
                }
                Visit::Buffer(span, sequence) => {
                    if sequence.anchors.is_empty() {
                        let end = span.end.min(self.packed_after_end(
                            sequence.buffer,
                            sequence.from,
                            sequence.to,
                        ));
                        (span.start..end, Kind::Packed)
                    } else {
                        stack.push(Visit::Close(entries.len()));
                        stack.push(Visit::Sequence(sequence));
                        (span, Kind::Anonymous)
                    }
                }
                Visit::Sequence(sequence) => {
                    let Sequence {
                        buffer,
                        from,
                        to,
                        anchors,
                    } = sequence;
                    // The base wrapper scans before the template wrapper. A
                    // packed sequence splits at its first anchor in that order.
                    let mut at = 0;
                    if second_phase != 0 && anchors[0].1 >= second_phase {
                        for (index, &(_, mount)) in anchors.iter().enumerate() {
                            projection_work += 1;
                            if projection_work > MAX_PROJECTION_WORK {
                                return None;
                            }
                            if mount < second_phase {
                                at = index;
                                break;
                            }
                        }
                    }
                    let target = anchors[at].0;
                    let mut row = from;
                    while self.row_stop(buffer, row) <= target {
                        row = self.row_stop(buffer, row);
                    }
                    let stop = self.row_stop(buffer, row);
                    let left = anchors.partition_point(|&(target, _)| target < row);
                    let right = anchors.partition_point(|&(target, _)| target < stop);
                    push_slice(
                        self,
                        &mut stack,
                        Sequence {
                            buffer,
                            from: stop,
                            to,
                            anchors: &anchors[right..],
                        },
                        &mut projection_work,
                        packed_blockers,
                    )?;
                    stack.push(Visit::Row(Sequence {
                        buffer,
                        from: row,
                        to: stop,
                        anchors: &anchors[left..right],
                    }));
                    push_slice(
                        self,
                        &mut stack,
                        Sequence {
                            buffer,
                            from,
                            to: row,
                            anchors: &anchors[..left],
                        },
                        &mut projection_work,
                        packed_blockers,
                    )?;
                    continue;
                }
                Visit::Row(Sequence {
                    buffer,
                    from,
                    to,
                    anchors,
                }) => {
                    let (target, mount) = anchors[0];
                    let kind = if from == target {
                        Kind::Mount(mount)
                    } else {
                        stack.push(Visit::Close(entries.len()));
                        stack.push(Visit::Sequence(Sequence {
                            buffer,
                            from: from + 1,
                            to,
                            anchors,
                        }));
                        if self.term(Place::Row(buffer, from)).unwrap() < self.named {
                            Kind::Tree
                        } else {
                            Kind::Anonymous
                        }
                    };
                    (self.row_span(buffer, from), kind)
                }
            };
            if entries.len() == MAX_ENTRIES {
                return None;
            }
            entries.push(Entry {
                span,
                stop: entries.len() + 1,
                kind,
            });
        }
        entries.shrink_to_fit();
        Some(ColdMountLookup {
            entries,
            packed_blockers,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Body, ColdMountBoundary, ColdMountLookup, Entry, Kind, Layout, MAX_ENTRIES, Object, Targets,
    };
    use crate::Parser;

    #[test]
    fn lookup_declines_a_topology_beyond_its_entry_budget() {
        let object = |children| Object {
            start: 0,
            end: 0,
            weight: 1,
            body: Body::Tree {
                term: 1,
                children,
                ahead: 0,
            },
        };
        let mut objects = (0..MAX_ENTRIES).map(|_| object(vec![])).collect::<Vec<_>>();
        objects.push(object((0..MAX_ENTRIES).collect()));
        let layout = Layout {
            objects,
            root: MAX_ENTRIES,
            named: 2,
            sql_hashes: Default::default(),
        };
        let mut targets = Targets::default();
        targets.path.insert(layout.root);
        targets.visible.insert(0, 0);
        assert!(layout.materialize(&targets, 1, false).is_none());
    }

    #[test]
    fn rebased_after_scan_respects_unpromoted_buffers_and_named_ancestors() {
        let entry = |kind, span, stop| Entry { kind, span, stop };
        let lookup = ColdMountLookup {
            entries: vec![
                entry(Kind::Tree, 0..20, 5),
                entry(Kind::Packed, 0..4, 2),
                entry(Kind::Tree, 4..14, 5),
                entry(Kind::Packed, 5..7, 4),
                entry(Kind::Mount(0), 8..12, 5),
            ],
            packed_blockers: true,
        };
        assert_eq!(
            lookup.find(3, 2.0, 0, |_| ColdMountBoundary::Replace {
                bracketed: true
            }),
            Some(0)
        );
        assert_eq!(lookup.resolve_after(0, 3, |_| false), Some(None));
        assert_eq!(lookup.resolve_after(0, 6, |_| false), Some(None));
        assert_eq!(lookup.resolve_after(0, 7, |_| false), Some(Some(0)));
        assert_eq!(lookup.resolve_after(0, 7, |_| true), Some(None));
        assert_eq!(lookup.resolve_after(0, 20, |_| false), Some(None));
    }

    #[test]
    fn cold_mount_anchors_belong_to_one_current_tree() {
        let parser = Parser::stock_json();
        let units: Vec<u16> = "[1,2]".encode_utf16().collect();
        let parse = || {
            parser
                .parse_lr_utf16_retaining_cold_layout(&units, true)
                .unwrap()
        };
        let mut a = parse();
        let b = parse();
        let anchor = a.root().children().next().unwrap();
        assert!(a.cold_mount_lookup(&[anchor]).is_some());
        assert!(a.cold_mount_lookup(&[anchor, anchor]).is_none());
        assert!(
            a.cold_mount_lookup(&[anchor, anchor.children().next().unwrap()])
                .is_none()
        );
        assert!(
            a.cold_mount_lookup(&[b.root().children().next().unwrap()])
                .is_none()
        );
        a.project_glr_ranges(|unit| unit * 2);
        assert!(
            a.cold_mount_lookup(&[a.root().children().next().unwrap()])
                .is_none()
        );
        let c = parser.parse_lr_utf16(&units, true).unwrap();
        assert!(
            c.cold_mount_lookup(&[c.root().children().next().unwrap()])
                .is_none()
        );
    }
}
