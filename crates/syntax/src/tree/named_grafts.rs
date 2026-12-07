use std::ops::Range;

use super::{Arena, SyntaxTree, TreeBuilder, Work};

/// A complete, standalone named Tree that the live LR loop actually consumed.
/// The span and the frozen records use the new document's coordinates.
pub(crate) struct NamedGraft {
    pub(crate) term: u16,
    pub(crate) span: Range<usize>,
    pub(crate) records: Range<usize>,
}

impl SyntaxTree {
    pub(crate) fn restore_named_grafts(
        mut self,
        source: &TreeBuilder,
        grafts: &[NamedGraft],
        work: &Work,
    ) -> Option<Self> {
        if grafts.is_empty() {
            return Some(self);
        }
        // Rebuild parent links in postorder. Never expand a retained subtree
        // into the temporary packed tree. No structural proof references it yet.
        if !work.try_spend(self.nodes.len().saturating_mul(4)) {
            return None;
        }
        let mut arena = Arena::default();
        let mut ids = Vec::with_capacity(self.nodes.len());
        let mut pending = grafts.iter().peekable();
        for mut node in self.nodes.unshared().drain(..) {
            if let Some(graft) = pending.next_if(|g| {
                g.span == node.range
                    && g.term == node.term
                    && node.children.is_empty()
                    && !node.packed
            }) {
                arena.share(&source.nodes, graft.records.clone(), 0);
            } else {
                for child in &mut node.children {
                    *child = ids[*child];
                }
                arena.push(node);
            }
            ids.push(arena.len() - 1);
        }
        if pending.next().is_some() {
            return None;
        }
        self.nodes = arena;
        Some(self)
    }
}
