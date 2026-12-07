//! Last actual marker in a GLR branch's local output buffer. Arena nodes also
//! record suppressed transitions so that winner reconstruction can check them.
use super::{Roots, TreeBuilder};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkerKind {
    Context,
    Lookahead,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct MarkerTail(Option<Tail>);

#[derive(Clone, Copy)]
struct Tail {
    node: usize,
    end: usize,
    zero_id: bool,
    kind: MarkerKind,
}

impl MarkerTail {
    pub(crate) fn kind(self, tree: &TreeBuilder, roots: Roots) -> Option<MarkerKind> {
        let tail = self.0?;
        (tree.last_root(roots) == Some(tail.node)).then_some(tail.kind)
    }

    pub(crate) fn split(&mut self, reduce_pos: usize) {
        // Stack.split copies the last record if its ID is zero or its end
        // lies beyond reducePos. Older shared records are not local.
        self.0 = self.0.filter(|r| r.zero_id || r.end > reduce_pos);
    }

    pub(crate) fn record(
        &mut self,
        tree: &TreeBuilder,
        roots: Roots,
        kind: MarkerKind,
        id: usize,
        end: usize,
    ) -> bool {
        let node = tree.node_count();
        if self.kind(tree, roots) == Some(kind) {
            self.0.as_mut().unwrap().node = node;
            false
        } else {
            self.0 = Some(Tail {
                node,
                end,
                zero_id: id == 0,
                kind,
            });
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::Work;

    #[test]
    fn split_copies_only_local_zero_id_or_skipped_suffix() {
        let mut arena = TreeBuilder::for_glr(true, 0);
        arena.track_local_markers = true;
        arena.physical_lookahead = Some(Vec::new());
        let mut roots = Roots::default();
        let work = Work::for_test(4096);
        let mut tail = MarkerTail::default();
        arena
            .observe_lookahead(&mut roots, 1, 0, 40, &mut tail, &work)
            .unwrap();
        let mut zero = tail;
        zero.split(1);
        let mut sibling = roots;
        arena
            .observe_lookahead(&mut sibling, 1, 40, 50, &mut zero, &work)
            .unwrap();
        assert!(!arena.physical_lookahead.as_ref().unwrap().last().unwrap().3);
        arena.leaf(&mut roots, 1, 1..2);
        arena
            .observe_lookahead(&mut roots, 3, 40, 50, &mut tail, &work)
            .unwrap();
        for (reduce_pos, emits) in [(2, false), (3, true)] {
            let mut sibling = roots;
            let mut local = tail;
            local.split(reduce_pos);
            arena
                .observe_lookahead(&mut sibling, 3, 50, 60, &mut local, &work)
                .unwrap();
            arena.leaf(&mut sibling, 2, 3..4);
            arena.last_local_marker = local.kind(&arena, sibling);
            let rows = arena.winner_records(sibling, 4, &work).unwrap().unwrap();
            assert_eq!(
                rows.iter()
                    .filter(|r| r.size == 0)
                    .map(|r| r.id)
                    .collect::<Vec<_>>(),
                if emits {
                    vec![0, 40, 50, 60]
                } else {
                    vec![0, 40, 60]
                }
            );
        }
    }
}
