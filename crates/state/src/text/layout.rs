//! The logical line tree is independent of the backing byte or unit rope.
//! Positions here count lines, so edits never need to read long line strings.

use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

const BRANCH: usize = 32;

pub(crate) struct Layout<T, C = ()>(Arc<Node<T, C>>);

struct Node<T, C> {
    lines: usize,
    children: Children<T, C>,
    cache: C,
    // Materialize only the requested level, using slices of the backing rope.
    views: OnceLock<Box<[T]>>,
}

enum Children<T, C> {
    Ready(Box<[Layout<T, C>]>),
    // Regrouping a large span can require a new branch at every level.
    // Do not recursively rebuild the interiors of repeated subtrees.
    Group {
        parts: Vec<Layout<T, C>>,
        packed: OnceLock<Box<[Layout<T, C>]>>,
    },
}

impl<T, C> Clone for Layout<T, C> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T, C: Default> Default for Layout<T, C> {
    fn default() -> Self {
        Self::leaf(1)
    }
}

/// Lines touched by a position range. A zero-length position range still
/// touches one line. Flags distinguish partial lines from whole ones.
pub(crate) struct Span {
    pub lines: Range<usize>,
    pub cut_start: bool,
    pub cut_end: bool,
}

impl Span {
    fn whole(lines: Range<usize>) -> Self {
        Self {
            lines,
            cut_start: false,
            cut_end: false,
        }
    }
}

impl<T, C: Default> Layout<T, C> {
    fn new(lines: usize, children: Vec<Self>) -> Self {
        Self(Arc::new(Node {
            lines,
            children: Children::Ready(children.into()),
            cache: C::default(),
            views: OnceLock::new(),
        }))
    }

    fn leaf(lines: usize) -> Self {
        debug_assert!((1..=BRANCH).contains(&lines));
        Self::new(lines, Vec::new())
    }

    fn lines(&self) -> usize {
        self.0.lines
    }

    fn nodes(&self) -> &[Self] {
        match &self.0.children {
            Children::Ready(nodes) => nodes,
            Children::Group { parts, packed } => {
                packed.get_or_init(|| Self::chunk(self.lines(), parts.iter().cloned()).into())
            }
        }
    }

    fn is_leaf(&self) -> bool {
        matches!(&self.0.children, Children::Ready(nodes) if nodes.is_empty())
    }

    #[cfg(test)]
    pub(crate) fn drop_probe(&self) -> impl Fn() -> bool + use<T, C> {
        let weak = Arc::downgrade(&self.0);
        move || weak.strong_count() == 0
    }

    // A retained logical node (including a child view) keeps its own cache.
    pub(crate) fn cache(&self) -> &C {
        &self.0.cache
    }

    pub(crate) fn same_node(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn children(&self, mut view: impl FnMut(Range<usize>, Self) -> T) -> Option<&[T]> {
        (!self.is_leaf()).then(|| {
            self.0
                .views
                .get_or_init(|| {
                    let mut start = 0;
                    self.nodes()
                        .iter()
                        .map(|child| {
                            let end = start + child.lines();
                            let result = view(start..end, child.clone());
                            start = end;
                            result
                        })
                        .collect()
                })
                .as_ref()
        })
    }

    pub(crate) fn from_lines(lines: usize) -> Self {
        if lines <= BRANCH {
            return Self::leaf(lines);
        }
        Self::pack(
            (0..lines)
                .step_by(BRANCH)
                .map(|i| Self::leaf((lines - i).min(BRANCH)))
                .collect(),
        )
    }

    pub(crate) fn from_children(parts: Vec<Self>) -> Self {
        Self::new(parts.iter().map(Self::lines).sum(), parts)
    }

    fn pack(parts: Vec<Self>) -> Self {
        let lines = parts.iter().map(Self::lines).sum();
        if lines < BRANCH {
            return Self::leaf(lines);
        }
        let mut output = Self::chunk(lines, parts);
        if output.len() == 1 {
            output.pop().unwrap()
        } else {
            Self::new(lines, output)
        }
    }

    fn chunk(lines: usize, parts: impl IntoIterator<Item = Self>) -> Vec<Self> {
        let mut packer = Packer {
            target: BRANCH.max(lines / BRANCH),
            output: Vec::new(),
            group: Vec::new(),
            group_lines: 0,
        };
        for part in parts {
            packer.add(part);
        }
        packer.flush();
        packer.output
    }

    pub(crate) fn slice(&self, span: Span) -> Self {
        // Packing fewer than 32 lines always makes a fresh leaf, even for
        // the full range of an existing leaf.
        if span.lines.len() < BRANCH {
            return Self::leaf(span.lines.len());
        }
        let mut parts = Vec::new();
        self.collect(span, false, false, &mut parts);
        Self::pack(parts)
    }

    // An open edge is an edit seam inside a line, not an implied break
    // between children. Descend to that leaf even for a whole subtree.
    fn collect(&self, span: Span, join_left: bool, open_right: bool, parts: &mut Vec<Self>) {
        if self.is_leaf() {
            let lines = span.lines.len();
            if join_left {
                let joined = parts.pop().expect("open edge follows a leaf").lines() + lines - 1;
                if joined <= BRANCH {
                    parts.push(Self::leaf(joined));
                } else {
                    parts.push(Self::leaf(joined / 2));
                    parts.push(Self::leaf(joined - joined / 2));
                }
            } else if lines == self.lines() && !span.cut_start && !span.cut_end {
                parts.push(self.clone());
            } else {
                parts.push(Self::leaf(lines));
            }
            return;
        }
        let mut pos = 0;
        for child in self.nodes() {
            let end = pos + child.lines();
            if span.lines.start < end && pos < span.lines.end {
                let first = pos <= span.lines.start;
                let last = end >= span.lines.end;
                let left = join_left && first;
                let right = open_right && last;
                let local = Span {
                    lines: span.lines.start.saturating_sub(pos)..span.lines.end.min(end) - pos,
                    cut_start: first && span.cut_start,
                    cut_end: last && span.cut_end,
                };
                if !left
                    && !right
                    && !local.cut_start
                    && !local.cut_end
                    && local.lines.len() == child.lines()
                {
                    parts.push(child.clone());
                } else {
                    child.collect(local, left, right, parts);
                }
            }
            pos = end;
            if pos >= span.lines.end {
                break;
            }
        }
    }

    pub(crate) fn replace(&self, span: Span, insert: &Self, empty: bool) -> Self {
        if self.is_leaf() && insert.is_leaf() {
            return Self::from_lines(self.lines() - span.lines.len() + insert.lines());
        }
        // A local edit can retain the parent grouping when the updated
        // child stays within the two size thresholds.
        if insert.lines() < self.lines() {
            let mut pos = 0;
            for (index, child) in self.nodes().iter().enumerate() {
                let end = pos + child.lines();
                if pos <= span.lines.start && span.lines.end <= end {
                    let local = Span {
                        lines: span.lines.start - pos..span.lines.end - pos,
                        ..span
                    };
                    let removed_child =
                        local.lines.len() == child.lines() && !local.cut_start && !local.cut_end;
                    let updated = child.replace(local, insert, empty);
                    let lines = self.lines() - child.lines() + updated.lines();
                    if updated.lines() < lines / 16 && updated.lines() > lines / 64 {
                        let mut children = self.nodes().to_vec();
                        children[index] = updated;
                        return Self::new(lines, children);
                    }
                    return self.splice(Span::whole(pos..end), &updated, empty && removed_child);
                }
                pos = end;
            }
        }
        self.splice(span, insert, empty)
    }

    fn splice(&self, span: Span, insert: &Self, empty: bool) -> Self {
        let mut parts = Vec::new();
        self.collect(
            Span::whole(0..span.lines.start + 1),
            false,
            true,
            &mut parts,
        );
        if !empty {
            insert.collect(Span::whole(0..insert.lines()), true, true, &mut parts);
        }
        self.collect(
            Span::whole(span.lines.end - 1..self.lines()),
            true,
            false,
            &mut parts,
        );
        Self::pack(parts)
    }
}

struct Packer<T, C> {
    target: usize,
    output: Vec<Layout<T, C>>,
    group: Vec<Layout<T, C>>,
    group_lines: usize,
}

impl<T, C: Default> Packer<T, C> {
    fn add(&mut self, node: Layout<T, C>) {
        let lines = node.lines();
        if lines > self.target * 2 && !node.is_leaf() {
            for child in node.nodes() {
                self.add(child.clone());
            }
        } else if lines > self.target / 2
            && (self.group_lines == 0 || self.group_lines > self.target / 2)
        {
            self.flush();
            self.output.push(node);
        } else if node.is_leaf()
            && let Some(last) = self.group.last_mut()
            && last.is_leaf()
            && lines + last.lines() <= BRANCH
        {
            *last = Layout::leaf(last.lines() + lines);
            self.group_lines += lines;
        } else {
            if self.group_lines + lines > self.target {
                self.flush();
            }
            self.group_lines += lines;
            self.group.push(node);
        }
    }

    fn flush(&mut self) {
        if self.group_lines != 0 {
            self.output.push(if self.group.len() == 1 {
                self.group.pop().unwrap()
            } else {
                let parts = std::mem::take(&mut self.group);
                if self.group_lines > i32::MAX as usize {
                    // Beyond the signed line counts used by the JS balancing
                    // shifts, retain the shared branches instead of repacking.
                    Layout::new(self.group_lines, parts)
                } else if self.group_lines <= BRANCH {
                    Layout::pack(parts)
                } else {
                    Layout(Arc::new(Node {
                        lines: self.group_lines,
                        cache: C::default(),
                        children: Children::Group {
                            parts,
                            packed: OnceLock::new(),
                        },
                        views: OnceLock::new(),
                    }))
                }
            });
            self.group_lines = 0;
        }
    }
}
