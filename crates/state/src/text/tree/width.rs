//! Width witnesses in UTF-8 leaves. A retained byte marks a long Latin-1
//! substring of a wide line. It does not alter the text or scalar offsets.
use super::{Arc, Kind, Node, Range, Tree};

impl Tree {
    pub(in crate::text) fn wide(&self) -> bool {
        self.0.as_ref().is_some_and(|n| n.wide)
    }
    pub(in crate::text) fn has_width(&self, range: Range<usize>) -> bool {
        self.0.as_ref().is_some_and(|n| n.has_width(range))
    }
    pub(in crate::text) fn mark_width(&mut self, range: Range<usize>, add: bool) {
        if let Some(root) = &mut self.0 {
            Node::mark(root, range, add);
        }
    }
}
impl Node {
    fn has_width(&self, range: Range<usize>) -> bool {
        if !self.wide || range.is_empty() {
            return false;
        }
        if range == (0..self.len) {
            return true;
        }
        match &self.kind {
            Kind::Leaf(l) => {
                let i = l
                    .retained
                    .partition_point(|&p| usize::from(p) < range.start);
                l.retained
                    .get(i)
                    .is_some_and(|&p| usize::from(p) < range.end)
                    || l.text[range].chars().any(|c| c > '\u{ff}')
            }
            Kind::Branch(a, b) => {
                range.start < a.len && a.has_width(range.start..range.end.min(a.len))
                    || range.end > a.len
                        && b.has_width(range.start.saturating_sub(a.len)..range.end - a.len)
            }
        }
    }
    fn mark(node: &mut Arc<Self>, range: Range<usize>, add: bool) {
        if !add && !node.wide {
            return;
        }
        let n = Arc::make_mut(node);
        match &mut n.kind {
            Kind::Leaf(l) => {
                let mut marks = l.retained.to_vec();
                marks.retain(|&p| !range.contains(&usize::from(p)));
                if add {
                    debug_assert_eq!(range.len(), 1);
                    let at = range.start as u16;
                    marks.insert(marks.partition_point(|&p| p < at), at);
                }
                l.retained = marks.into();
                n.wide = !l.retained.is_empty() || l.text.chars().any(|c| c > '\u{ff}');
            }
            Kind::Branch(a, b) => {
                if range.start < a.len {
                    Self::mark(a, range.start..range.end.min(a.len), add);
                }
                if range.end > a.len {
                    Self::mark(b, range.start.saturating_sub(a.len)..range.end - a.len, add);
                }
                n.wide = a.wide || b.wide;
            }
        }
    }
}
