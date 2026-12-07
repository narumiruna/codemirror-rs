use std::{
    fmt,
    iter::FusedIterator,
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};

use crate::{
    EditError,
    text::layout::{Layout, Span},
};

const LEAF_UNITS: usize = 1024;
// A contiguous UTF-16 output must fit the byte limit of a Vec allocation.
const MAX_UNITS: usize = isize::MAX as usize / size_of::<u16>();
const LF: u16 = b'\n' as u16;

mod width;
use width::FlatWidth;

type Link = Option<Arc<Node>>;

/// Persistent, lossless UTF-16 text. Every code unit offset is valid, including
/// the position between the two units of a surrogate pair.
///
/// Stored line breaks each occupy one unit. CR and LF within a line are content,
/// not stored breaks. An empty document has one empty line.
#[derive(Clone)]
pub struct Text(Link, Layout<Text, Mutex<FlatWidth>>);

impl Default for Text {
    fn default() -> Self {
        static EMPTY: LazyLock<Text> = LazyLock::new(|| Text(None, Layout::default()));
        EMPTY.clone()
    }
}

/// One logical line in the original document's UTF-16 coordinates.
/// `text` shares the line's content without its stored ending.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    pub number: usize,
    pub range: Range<usize>,
    pub text: Text,
}

impl Text {
    /// Parse the default line endings (LF, CRLF, or CR) as stored breaks.
    /// Keep all other units, including unpaired surrogates.
    pub fn from_units(units: &[u16]) -> Result<Self, EditError> {
        super::input::split_lines(units, &[])
    }

    /// Create text with a stored break between each pair of lines.
    /// Return [`EditError::InvalidRange`] if there are no lines, or
    /// [`EditError::LengthOverflow`] if the result is too long.
    pub fn from_lines(lines: &[&[u16]]) -> Result<Self, EditError> {
        let (first, rest) = lines.split_first().ok_or(EditError::InvalidRange)?;
        let mut len = checked_len(0, first.len())?;
        for line in rest {
            len = checked_len(checked_len(len, 1)?, line.len())?;
        }
        if len == 0 {
            return Ok(Self::default());
        }
        let mut units = lines
            .iter()
            .flat_map(|line| std::iter::once(None).chain(line.iter().copied().map(Some)))
            .skip(1);
        Ok(Self(
            Some(build(&mut units, len)),
            Layout::from_lines(lines.len()),
        ))
    }

    // The numeric adapter has already validated each child's geometry. Join
    // the checked ropes with an indexed break, retaining the logical tree.
    pub(super) fn from_children(children: Vec<Self>) -> Result<Self, EditError> {
        let mut parts = children.into_iter();
        let first = parts.next().ok_or(EditError::InvalidRange)?;
        let mut length = first.len();
        let mut layouts = vec![first.1];
        let mut rope = first.0;
        let separator = Self::from_lines(&[&[], &[]])?;
        for part in parts {
            length = checked_len(checked_len(length, 1)?, part.len())?;
            layouts.push(part.1);
            rope = concat(concat(rope, separator.0.clone()), part.0);
        }
        Ok(Self(rope, Layout::from_children(layouts)))
    }

    /// Return the number of code units, including stored breaks.
    pub fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |node| node.len)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// Count logical lines, including the empty final line after a break.
    pub fn line_count(&self) -> usize {
        1 + self.0.as_ref().map_or(0, |node| node.breaks)
    }

    /// Direct children of the logical line tree, or `None` for a leaf.
    /// Stored breaks between children do not belong to either child.
    /// For line counts above `i32::MAX`, balancing uses native counts instead
    /// of JavaScript's signed 32-bit shifts.
    pub fn children(&self) -> Option<&[Self]> {
        self.1.children(|lines, layout| {
            let start = self.line_start(lines.start);
            let end = self.line_end(lines.end - 1);
            Self(self.slice_rope(start..end), layout)
        })
    }

    /// Whether both values refer to the same logical text node.
    pub fn same_node(&self, other: &Self) -> bool {
        self.1.same_node(&other.1)
    }

    fn line_start(&self, line: usize) -> usize {
        if line == 0 {
            0
        } else {
            self.0.as_ref().unwrap().break_at(line - 1).unwrap() + 1
        }
    }

    fn line_end(&self, line: usize) -> usize {
        self.0
            .as_ref()
            .and_then(|node| node.break_at(line))
            .unwrap_or(self.len())
    }

    fn line_span(&self, range: &Range<usize>) -> Span {
        let line = |at| self.0.as_ref().map_or(0, |node| node.breaks_before(at));
        let first = line(range.start);
        let last = line(range.end);
        Span {
            lines: first..last + 1,
            cut_start: range.start != self.line_start(first),
            cut_end: range.end != self.line_end(last),
        }
    }

    /// Get a one-based line, or `None` if that number is out of range.
    pub fn line(&self, number: usize) -> Option<Line> {
        if !(1..=self.line_count()).contains(&number) {
            return None;
        }
        let root = self.0.as_ref();
        let start = if number == 1 {
            0
        } else {
            root?.break_at(number - 2)? + 1
        };
        let end = root
            .and_then(|node| node.break_at(number - 1))
            .unwrap_or(self.len());
        let range = start..end;
        Some(Line {
            number,
            text: self.slice(range.clone()).ok()?,
            range,
        })
    }

    /// Get the line containing this unit offset. A stored break belongs to
    /// the preceding line. EOF belongs to the final line.
    pub fn line_at(&self, position: usize) -> Option<Line> {
        if position > self.len() {
            return None;
        }
        self.line(
            1 + self
                .0
                .as_ref()
                .map_or(0, |node| node.breaks_before(position)),
        )
    }

    /// Read the given unit range without copying its text. Emit LF for stored
    /// breaks. Any in-bounds unit endpoint is valid, even within a surrogate pair.
    pub fn iter_units(&self, range: Range<usize>) -> Result<Units, EditError> {
        self.check_range(&range)?;
        let mut units = Units {
            pending: Vec::new(),
            leaf: None,
            offset: range.start,
            remaining: range.len(),
        };
        if let Some(root) = &self.0
            && !range.is_empty()
        {
            units.descend(root.clone());
        }
        Ok(units)
    }

    /// Copy the text, emitting LF for each stored break.
    pub fn to_units(&self) -> Vec<u16> {
        let mut units = Vec::with_capacity(self.len());
        for leaf in self.leaves() {
            units.extend_from_slice(&leaf.units);
        }
        units
    }

    /// Copy the requested units and emit `separator` for each stored break.
    /// An empty separator omits those breaks. Content CR, LF, and surrogate
    /// units are not changed. Return an error for an invalid range or if the
    /// resulting sequence is too long.
    pub fn slice_units(
        &self,
        range: Range<usize>,
        separator: &[u16],
    ) -> Result<Vec<u16>, EditError> {
        let slice = self.slice(range)?;
        let breaks = slice.line_count() - 1;
        let inserted = breaks
            .checked_mul(separator.len())
            .ok_or(EditError::LengthOverflow)?;
        let size = checked_len(slice.len() - breaks, inserted)?;
        let mut units = Vec::with_capacity(size);
        units.extend(slice.joined_units(separator));
        Ok(units)
    }

    pub(super) fn joined_units<'a>(
        &'a self,
        separator: &'a [u16],
    ) -> impl Iterator<Item = u16> + 'a {
        self.leaves()
            .flat_map(Leaf::logical_units)
            .flat_map(move |unit| {
                let break_units = if unit.is_none() { separator } else { &[] };
                unit.into_iter().chain(break_units.iter().copied())
            })
    }

    /// Copy each logical line without its stored break. Preserve content CR and LF.
    pub fn to_lines(&self) -> Vec<Vec<u16>> {
        let mut lines = Vec::new();
        let mut line = Vec::new();
        for leaf in self.leaves() {
            let mut start = 0;
            for &offset in &leaf.breaks {
                let offset = usize::from(offset);
                line.extend_from_slice(&leaf.units[start..offset]);
                lines.push(std::mem::take(&mut line));
                start = offset + 1;
            }
            line.extend_from_slice(&leaf.units[start..]);
        }
        lines.push(line);
        lines
    }

    /// Return the requested code units, preserving their stored breaks.
    /// Return [`EditError::InvalidRange`] for a reversed or out-of-bounds range.
    pub fn slice(&self, range: Range<usize>) -> Result<Self, EditError> {
        self.check_range(&range)?;
        let layout = self.1.slice(self.line_span(&range));
        Ok(Self(self.slice_rope(range), layout))
    }

    fn slice_rope(&self, range: Range<usize>) -> Link {
        if range.is_empty() {
            return None;
        }
        let (_, tail) = split_packed(&self.0, range.start);
        let (mut piece, _) = split_packed(&tail, range.len());
        self.retain_slice_width(&mut piece, range);
        piece
    }

    /// Slice with CodeMirror's signed range clipping. Clamp the start to the
    /// document, then clamp the end to the interval from that start to EOF.
    /// Unlike [`Self::slice`], a reversed range produces empty text.
    pub fn slice_clipped(&self, range: Range<isize>) -> Self {
        self.slice(self.clip(range))
            .expect("range clipped to the document")
    }

    /// Concatenate two documents without adding a stored break.
    /// Return [`EditError::LengthOverflow`] if the result is too long.
    pub fn append(&self, other: &Self) -> Result<Self, EditError> {
        self.replace(self.len()..self.len(), other)
    }

    /// Replace a checked range, preserving unchanged content and stored breaks.
    /// Return [`EditError::LengthOverflow`] if the result is too long.
    pub fn replace(&self, range: Range<usize>, insert: &Self) -> Result<Self, EditError> {
        self.check_range(&range)?;
        checked_len(self.len() - range.len(), insert.len())?;
        let layout = self
            .1
            .replace(self.line_span(&range), &insert.1, insert.is_empty());
        // An empty replace inside a wide-backed line can join two short,
        // compact slices. Preserve that operation even though no units change.
        if range.is_empty() && insert.is_empty() && self.0.as_ref().is_none_or(|root| !root.wide) {
            return Ok(Self(self.0.clone(), layout));
        }
        let prefix = self.slice_rope(0..range.start);
        let suffix = self.slice_rope(range.end..self.len());
        Ok(Self(
            concat(concat(prefix, insert.0.clone()), suffix),
            layout,
        ))
    }

    /// Replace with the same clipping as [`Self::slice_clipped`]. A reversed
    /// range inserts at the clipped start without deleting any units.
    pub fn replace_clipped(&self, range: Range<isize>, insert: &Self) -> Result<Self, EditError> {
        self.replace(self.clip(range), insert)
    }

    pub(super) fn clip(&self, range: Range<isize>) -> Range<usize> {
        let clipped = |at| usize::try_from(at).unwrap_or(0).min(self.len());
        let start = clipped(range.start);
        start..clipped(range.end).max(start)
    }

    fn check_range(&self, range: &Range<usize>) -> Result<(), EditError> {
        if range.start > range.end || range.end > self.len() {
            Err(EditError::InvalidRange)
        } else {
            Ok(())
        }
    }

    fn leaves(&self) -> impl Iterator<Item = &Leaf> {
        let mut pending: Vec<_> = self.0.as_deref().into_iter().collect();
        std::iter::from_fn(move || {
            while let Some(node) = pending.pop() {
                match &node.kind {
                    Kind::Leaf(leaf) => return Some(leaf),
                    Kind::Branch(left, right) => pending.extend([right.as_ref(), left.as_ref()]),
                }
            }
            None
        })
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Text")
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                Arc::ptr_eq(a, b)
                    || (a.len == b.len
                        && self
                            .leaves()
                            .flat_map(Leaf::logical_units)
                            .eq(other.leaves().flat_map(Leaf::logical_units)))
            }
            _ => false,
        }
    }
}

impl Eq for Text {}

/// An owning, forward iterator over the units of a [`Text`] range. It owns
/// shared nodes from the original snapshot, not a flat copy of the range.
pub struct Units {
    pending: Vec<Arc<Node>>,
    leaf: Link,
    offset: usize,
    remaining: usize,
}

impl Units {
    fn descend(&mut self, mut node: Arc<Node>) {
        while let Kind::Branch(left, right) = &node.kind {
            node = if self.offset < left.len {
                self.pending.push(right.clone());
                left.clone()
            } else {
                self.offset -= left.len;
                right.clone()
            };
        }
        self.leaf = Some(node);
    }
}

impl Iterator for Units {
    type Item = u16;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        if self
            .leaf
            .as_ref()
            .is_some_and(|node| self.offset == node.len)
        {
            self.offset = 0;
            let next = self.pending.pop().expect("remaining units have a leaf");
            self.descend(next);
        }
        let Kind::Leaf(leaf) = &self.leaf.as_ref().expect("range has a leaf").kind else {
            unreachable!("leaf traversal cannot stop at a branch");
        };
        let unit = leaf.units[self.offset];
        self.offset += 1;
        self.remaining -= 1;
        if self.remaining == 0 {
            self.pending.clear();
            self.leaf = None;
        }
        Some(unit)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl ExactSizeIterator for Units {}
impl FusedIterator for Units {}

fn checked_len(retained: usize, inserted: usize) -> Result<usize, EditError> {
    retained
        .checked_add(inserted)
        .filter(|&len| len <= MAX_UNITS)
        .ok_or(EditError::LengthOverflow)
}

// A persistent AVL tree. Construction fills leaves; edits repack at their seams
// so no two adjacent leaves fit into one. Only boundary leaves are copied.
struct Node {
    len: usize,
    breaks: usize,
    height: u8,
    wide: bool,
    kind: Kind,
}

enum Kind {
    Leaf(Leaf),
    Branch(Arc<Node>, Arc<Node>),
}

struct Leaf {
    // Sparse offsets witnessing a retained wide line backing, not text units.
    retained: Box<[u16]>,
    units: Box<[u16]>,
    // Offset of each stored break within the leaf. Its unit value is LF.
    breaks: Box<[u16]>,
}

impl Leaf {
    fn logical_units(&self) -> impl Iterator<Item = Option<u16>> + '_ {
        let mut breaks = self.breaks.iter().copied().peekable();
        self.units
            .iter()
            .copied()
            .enumerate()
            .map(move |(i, unit)| {
                if breaks.next_if_eq(&(i as u16)).is_some() {
                    None
                } else {
                    Some(unit)
                }
            })
    }

    fn split(&self, at: usize) -> (Link, Link) {
        let at_offset = at as u16;
        let boundary = self.breaks.partition_point(|&offset| offset < at_offset);
        let (left, right) = self.units.split_at(at);
        let (early, late) = self.breaks.split_at(boundary);
        let mid = self.retained.partition_point(|&offset| offset < at_offset);
        (
            Some(Node::leaf(
                left.into(),
                early.into(),
                self.retained[..mid].into(),
            )),
            Some(Node::leaf(
                right.into(),
                late.iter().map(|&offset| offset - at_offset).collect(),
                self.retained[mid..]
                    .iter()
                    .map(|&offset| offset - at_offset)
                    .collect(),
            )),
        )
    }

    fn merge(&self, right: &Self) -> Link {
        let left = self.units.len();
        (left + right.units.len() <= LEAF_UNITS).then(|| {
            Node::leaf(
                [&*self.units, &*right.units].concat().into_boxed_slice(),
                self.breaks
                    .iter()
                    .copied()
                    .chain(right.breaks.iter().map(|offset| offset + left as u16))
                    .collect(),
                self.retained
                    .iter()
                    .copied()
                    .chain(right.retained.iter().map(|offset| offset + left as u16))
                    .collect(),
            )
        })
    }
}

impl Node {
    fn leaf(units: Box<[u16]>, breaks: Box<[u16]>, retained: Box<[u16]>) -> Arc<Self> {
        debug_assert!((1..=LEAF_UNITS).contains(&units.len()));
        Arc::new(Self {
            len: units.len(),
            breaks: breaks.len(),
            height: 1,
            wide: !retained.is_empty() || units.iter().any(|&u| u > 0xff),
            kind: Kind::Leaf(Leaf {
                units,
                breaks,
                retained,
            }),
        })
    }

    fn branch(left: Arc<Self>, right: Arc<Self>) -> Arc<Self> {
        debug_assert!(left.height.abs_diff(right.height) <= 1);
        // Each branch covers part of a length-checked document.
        Arc::new(Self {
            len: left.len + right.len,
            breaks: left.breaks + right.breaks,
            height: left.height.max(right.height) + 1,
            wide: left.wide || right.wide,
            kind: Kind::Branch(left, right),
        })
    }

    fn children(&self) -> (&Arc<Self>, &Arc<Self>) {
        match &self.kind {
            Kind::Branch(left, right) => (left, right),
            Kind::Leaf(_) => unreachable!("a leaf has no children"),
        }
    }

    fn break_at(&self, index: usize) -> Option<usize> {
        match &self.kind {
            Kind::Leaf(leaf) => leaf.breaks.get(index).copied().map(usize::from),
            Kind::Branch(left, _) if index < left.breaks => left.break_at(index),
            Kind::Branch(left, right) => {
                right.break_at(index - left.breaks).map(|at| left.len + at)
            }
        }
    }

    fn breaks_before(&self, offset: usize) -> usize {
        if offset == self.len {
            return self.breaks;
        }
        match &self.kind {
            Kind::Leaf(leaf) => leaf.breaks.partition_point(|&at| usize::from(at) < offset),
            Kind::Branch(left, right) if offset >= left.len => {
                left.breaks + right.breaks_before(offset - left.len)
            }
            Kind::Branch(left, _) => left.breaks_before(offset),
        }
    }

    fn leaf_at(&self, offset: usize) -> &Leaf {
        match &self.kind {
            Kind::Leaf(leaf) => leaf,
            Kind::Branch(left, right) if offset >= left.len => right.leaf_at(offset - left.len),
            Kind::Branch(left, _) => left.leaf_at(offset),
        }
    }
}

fn build(units: &mut impl Iterator<Item = Option<u16>>, len: usize) -> Arc<Node> {
    if len <= LEAF_UNITS {
        let mut buffer = Vec::with_capacity(len);
        let mut breaks = Vec::new();
        for (index, unit) in units.take(len).enumerate() {
            buffer.push(unit.unwrap_or_else(|| {
                breaks.push(index as u16);
                LF
            }));
        }
        Node::leaf(buffer.into(), breaks.into(), Box::default())
    } else {
        // Split by leaf count; only the last leaf can be less than full.
        let middle = (len.div_ceil(LEAF_UNITS) / 2) * LEAF_UNITS;
        Node::branch(build(units, middle), build(units, len - middle))
    }
}

fn split(node: &Arc<Node>, at: usize) -> (Link, Link) {
    if at == 0 {
        return (None, Some(node.clone()));
    }
    if at == node.len {
        return (Some(node.clone()), None);
    }
    match &node.kind {
        Kind::Leaf(leaf) => leaf.split(at),
        Kind::Branch(left, right) => match at.cmp(&left.len) {
            std::cmp::Ordering::Less => {
                let (prefix, tail) = split(left, at);
                (prefix, join(tail, Some(right.clone())))
            }
            std::cmp::Ordering::Equal => (Some(left.clone()), Some(right.clone())),
            std::cmp::Ordering::Greater => {
                let (head, suffix) = split(right, at - left.len);
                (join(Some(left.clone()), head), suffix)
            }
        },
    }
}

fn split_packed(root: &Link, at: usize) -> (Link, Link) {
    let Some(node) = root else {
        return (None, None);
    };
    let (left, right) = split(node, at);
    if at == 0 || at == node.len {
        (left, right)
    } else {
        // Only a fragment of a split leaf can now fit with its neighbor.
        (pack_edge(left, false), pack_edge(right, true))
    }
}

fn pack_edge(root: Link, front: bool) -> Link {
    let node = root?;
    let mid = if front {
        node.leaf_at(0).units.len()
    } else {
        node.len - node.leaf_at(node.len - 1).units.len()
    };
    if mid == 0 || mid == node.len {
        return Some(node);
    }
    let left = node.leaf_at(mid - 1);
    let right = node.leaf_at(mid);
    let Some(merged) = left.merge(right) else {
        return Some(node);
    };
    let prefix = split(&node, mid - left.units.len()).0;
    let suffix = split(&node, mid + right.units.len()).1;
    join(join(prefix, Some(merged)), suffix)
}

fn concat(left: Link, right: Link) -> Link {
    let Some(left) = left else { return right };
    let Some(right) = right else {
        return Some(left);
    };
    let last = left.leaf_at(left.len - 1);
    let first = right.leaf_at(0);
    let Some(middle) = last.merge(first) else {
        return Some(join_nodes(left, right));
    };
    let prefix = split(&left, left.len - last.units.len()).0;
    let suffix = split(&right, first.units.len()).1;
    join(join(prefix, Some(middle)), suffix)
}

fn join(left: Link, right: Link) -> Link {
    match (left, right) {
        (Some(left), Some(right)) => Some(join_nodes(left, right)),
        (None, rest) | (rest, None) => rest,
    }
}

// Descend the taller tree to matching heights, then rebuild the join path.
fn join_nodes(left: Arc<Node>, right: Arc<Node>) -> Arc<Node> {
    if left.height > right.height + 1 {
        let (a, b) = left.children();
        balance(a.clone(), join_nodes(b.clone(), right))
    } else if right.height > left.height + 1 {
        let (a, b) = right.children();
        balance(join_nodes(left, a.clone()), b.clone())
    } else {
        Node::branch(left, right)
    }
}

// A join can increase one child's height by one. Rotate to restore AVL balance.
fn balance(left: Arc<Node>, right: Arc<Node>) -> Arc<Node> {
    if left.height > right.height + 1 {
        let (a, b) = left.children();
        if a.height >= b.height {
            Node::branch(a.clone(), Node::branch(b.clone(), right))
        } else {
            let (c, d) = b.children();
            Node::branch(
                Node::branch(a.clone(), c.clone()),
                Node::branch(d.clone(), right),
            )
        }
    } else if right.height > left.height + 1 {
        let (a, b) = right.children();
        if b.height >= a.height {
            Node::branch(Node::branch(left, a.clone()), b.clone())
        } else {
            let (c, d) = a.children();
            Node::branch(
                Node::branch(left, c.clone()),
                Node::branch(d.clone(), b.clone()),
            )
        }
    } else {
        Node::branch(left, right)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_tree(text: &Text) {
        fn check_node(node: &Node, previous: &mut Option<usize>) {
            match &node.kind {
                Kind::Leaf(leaf) => {
                    assert_eq!(node.len, leaf.units.len());
                    assert_eq!(node.breaks, leaf.breaks.len());
                    assert_eq!(node.height, 1);
                    assert_eq!(
                        node.wide,
                        !leaf.retained.is_empty() || leaf.units.iter().any(|&u| u > 0xff)
                    );
                    assert!(leaf.retained.windows(2).all(|p| p[0] < p[1]));
                    assert!(
                        leaf.retained.iter().all(|at| usize::from(*at) < node.len
                            && leaf.breaks.binary_search(at).is_err())
                    );
                    assert!((1..=LEAF_UNITS).contains(&node.len));
                    if let Some(len) = previous.replace(node.len) {
                        assert!(len + node.len > LEAF_UNITS);
                    }
                    assert!(leaf.breaks.windows(2).all(|pair| pair[0] < pair[1]));
                    for &offset in &leaf.breaks {
                        assert_eq!(leaf.units[usize::from(offset)], LF);
                    }
                }
                Kind::Branch(left, right) => {
                    assert!(left.height.abs_diff(right.height) <= 1);
                    assert_eq!(node.height, 1 + left.height.max(right.height));
                    assert_eq!(node.len, left.len + right.len);
                    assert_eq!(node.breaks, left.breaks + right.breaks);
                    assert_eq!(node.wide, left.wide || right.wide);
                    check_node(left, previous);
                    check_node(right, previous);
                }
            }
        }
        if let Some(root) = &text.0 {
            check_node(root, &mut None);
        }
    }

    #[test]
    fn stored_breaks_and_raw_units_survive_edits() {
        let high = 0xd83d;
        let low = 0xde00;
        let line = [65, high, low, 13, LF];
        let text = Text::from_lines(&[&[], &line, &[high], &[]]).unwrap();
        assert_eq!(text.to_units(), [LF, 65, high, low, 13, LF, LF, high, LF]);
        assert_eq!(text.to_lines(), [vec![], line.into(), vec![high], vec![]]);
        let first = text.slice(2..3).unwrap();
        let second = text.slice(3..4).unwrap();
        assert_eq!(first.to_units(), [high]);
        assert_eq!(second.to_units(), [low]);
        assert_eq!(first.append(&second), text.slice(2..4));

        let content = text.slice(5..6).unwrap();
        let br = text.slice(6..7).unwrap();
        assert_eq!(content.to_units(), br.to_units());
        assert_ne!(content, br);
        assert_eq!(br.to_lines(), [Vec::<u16>::new(), Vec::new()]);
        let edited = text.replace(3..4, &br).unwrap();
        assert_eq!(
            edited.to_lines(),
            [vec![], vec![65, high], vec![13, LF], vec![high], vec![]]
        );
        assert_eq!(edited.replace(3..4, &second).unwrap(), text);
    }

    #[test]
    fn units_seek_to_leaf_seams_and_hold_the_source_snapshot() {
        let mut first = vec![65; LEAF_UNITS - 1];
        first.extend([0xd83d, 0xde00, 13, LF]);
        let text = Text::from_lines(&[&first, &[0xd800]]).unwrap();
        let mut units = text.iter_units(LEAF_UNITS - 1..text.len()).unwrap();
        let low_half = text.iter_units(LEAF_UNITS..LEAF_UNITS + 1).unwrap();
        assert_eq!(text.iter_units(text.len()..text.len()).unwrap().count(), 0);
        assert!(matches!(
            text.iter_units(0..text.len() + 1),
            Err(EditError::InvalidRange)
        ));
        let reversed = Range { start: 1, end: 0 };
        assert!(matches!(
            text.iter_units(reversed),
            Err(EditError::InvalidRange)
        ));
        drop(text);
        assert_eq!(units.len(), 6);
        assert_eq!(units.next(), Some(0xd83d));
        assert_eq!(units.len(), 5);
        assert_eq!(
            units.by_ref().collect::<Vec<_>>(),
            [0xde00, 13, LF, LF, 0xd800]
        );
        assert_eq!(units.next(), None);
        assert_eq!(units.next(), None);
        assert_eq!(low_half.collect::<Vec<_>>(), [0xde00]);
    }

    #[test]
    fn flat_width_is_keyed_by_the_logical_node_not_the_backing_rope() {
        let first = [65; 13];
        let mut lines = vec![&[][..]; 65];
        lines[0] = &first;
        lines[1] = &[0xd800];
        let parent = Text::from_lines(&lines).unwrap();
        let child = &parent.children().unwrap()[0];
        assert!(child.flattened_search_is_wide(0..15).unwrap());
        let changed = parent.append(&Text::from_units(&[66]).unwrap()).unwrap();
        let reused = &changed.children().unwrap()[0];
        assert!(child.same_node(reused));
        assert!(reused.flattened_search_is_wide(0..13).unwrap());
        assert!(!parent.flattened_search_is_wide(0..13).unwrap());
        assert!(!changed.flattened_search_is_wide(0..13).unwrap());
    }

    #[test]
    fn width_history_does_not_retain_documents_or_removed_units() {
        let mut units = vec![65; LEAF_UNITS * 2];
        units.push(0xd800);
        let original = Text::from_lines(&[&units]).unwrap();
        let mut last_leaf = original.0.as_ref().unwrap();
        while let Kind::Branch(_, right) = &last_leaf.kind {
            last_leaf = right;
        }
        assert_eq!(last_leaf.len, 1);
        let removed_leaf = Arc::downgrade(last_leaf);
        let old_root = Arc::downgrade(original.0.as_ref().unwrap());
        let old_layout_gone = original.1.drop_probe();
        let end = original.len();
        let cut = original.replace(end - 1..end, &Text::default()).unwrap();
        drop(original);
        assert!(old_layout_gone());
        assert!(old_root.upgrade().is_none());
        assert!(removed_leaf.upgrade().is_none());
        assert!(cut.flattened_search_is_wide(0..cut.len()).unwrap());
        let new_root = Arc::downgrade(cut.0.as_ref().unwrap());
        let new_layout_gone = cut.1.drop_probe();
        let last = cut.clone();
        drop(cut);
        assert!(!new_layout_gone());
        drop(last);
        assert!(new_layout_gone());
        assert!(new_root.upgrade().is_none());
    }

    #[test]
    fn checks_ranges_and_allows_empty_document() {
        let empty = Text::default();
        assert_eq!(Text::from_lines(&[]), Err(EditError::InvalidRange));
        assert_eq!(Text::from_lines(&[&[]]).unwrap(), empty);
        assert_eq!(empty.to_lines(), [Vec::<u16>::new()]);
        assert!(empty.is_empty());
        assert_eq!(empty.slice(0..1), Err(EditError::InvalidRange));

        let text = Text::from_lines(&[&[LF]]).unwrap();
        let end = 0;
        assert_eq!(text.slice(1..end), Err(EditError::InvalidRange));
        assert_eq!(text.replace(2..2, &empty), Err(EditError::InvalidRange));
        assert_eq!(text.slice(1..1).unwrap(), empty);
        assert_eq!(text.replace(0..1, &empty).unwrap(), empty);
    }

    #[test]
    fn checks_length_overflow_without_allocating_large_buffers() {
        assert_eq!(checked_len(MAX_UNITS - 1, 1), Ok(MAX_UNITS));
        assert_eq!(checked_len(MAX_UNITS, 1), Err(EditError::LengthOverflow));
        assert_eq!(checked_len(usize::MAX, 1), Err(EditError::LengthOverflow));

        let mut text = Text::from_lines(&[&[65]]).unwrap();
        while text.len() <= MAX_UNITS / 2 {
            text = text.append(&text).unwrap();
        }
        let len = text.len();
        assert_eq!(text.append(&text), Err(EditError::LengthOverflow));
        assert_eq!(
            text.replace(len..len, &text),
            Err(EditError::LengthOverflow)
        );
        assert_eq!(text.replace(0..len, &text).unwrap(), text);
        assert_eq!(text.slice(len - 1..len).unwrap().to_units(), [65]);

        let mut breaks = Text::from_lines(&[&[], &[]]).unwrap();
        while breaks.len() <= MAX_UNITS / 2 {
            breaks = breaks.append(&breaks).unwrap();
        }
        assert_eq!(
            breaks.slice_units(0..breaks.len(), &[LF, LF]),
            Err(EditError::LengthOverflow)
        );
    }

    #[test]
    fn small_edit_shares_the_other_leaves_of_a_large_line() {
        let units = vec![65; LEAF_UNITS * 1024];
        let original = Text::from_lines(&[&units]).unwrap();
        let pos = original.len() / 2 + 1;
        let edit = original
            .replace(pos..pos + 1, &Text::from_lines(&[&[], &[]]).unwrap())
            .unwrap();
        check_tree(&original);
        check_tree(&edit);
        assert_eq!(
            edit.slice(pos - 1..pos + 2).unwrap().to_lines(),
            [vec![65], vec![65]]
        );
        let shared = original
            .leaves()
            .zip(edit.leaves())
            .filter(|&(a, b)| std::ptr::eq(a, b))
            .count();
        assert_eq!(shared, 1023);
        fn contains_node(node: &Node, target: &Node) -> bool {
            std::ptr::eq(node, target)
                || match &node.kind {
                    Kind::Branch(left, right) => {
                        contains_node(left, target) || contains_node(right, target)
                    }
                    Kind::Leaf(_) => false,
                }
        }
        let (left, right) = original.0.as_ref().unwrap().children();
        let new_root = edit.0.as_ref().unwrap();
        assert!(contains_node(new_root, left.children().0));
        assert!(contains_node(new_root, right.children().1));
    }

    #[test]
    fn varied_splices_and_slices_preserve_tree_invariants() {
        let mut seed = 324_385_u32;
        let mut sample = |limit: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % limit
        };
        let mut text = Text::default();
        let mut expected = Vec::new();
        for i in 0..100 {
            let start = sample(text.len() + 1);
            let end = start + sample((text.len() - start).min(LEAF_UNITS) + 1);
            let line = vec![i; sample(3 * LEAF_UNITS)];
            let insert = Text::from_lines(&[&[0xd800, LF], &line, &[0xdc00]]).unwrap();
            text = text.replace(start..end, &insert).unwrap();
            expected.splice(
                start..end,
                [Some(0xd800), Some(LF), None]
                    .into_iter()
                    .chain(line.iter().copied().map(Some))
                    .chain([None, Some(0xdc00)]),
            );
            check_tree(&text);
            assert!(
                text.leaves()
                    .flat_map(Leaf::logical_units)
                    .eq(expected.iter().copied())
            );
            let from = sample(text.len() + 1);
            let to = from + sample(text.len() - from + 1);
            let slice = text.slice(from..to).unwrap();
            check_tree(&slice);
            assert!(
                slice
                    .leaves()
                    .flat_map(Leaf::logical_units)
                    .eq(expected[from..to].iter().copied())
            );
        }
    }
}
