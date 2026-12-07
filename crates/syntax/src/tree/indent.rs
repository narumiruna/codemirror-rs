//! Context changes from real shifts on the strict indentation profile. A repair
//! forks the roots; only marker IDs reachable from its winner can be packed.
use super::{LOOKAHEAD_BARRIER, ParseError, Roots, TreeBuilder, Work};

#[derive(Clone)]
pub(crate) struct IndentMarkers {
    pub(super) start: i64,
    pub(crate) close: Option<(usize, i64)>,
    pub(super) changes: Vec<(usize, i64, i64, bool)>,
}

impl TreeBuilder {
    pub(crate) fn track_indent(&mut self, start: i64) {
        self.indent.get_or_insert_with(|| IndentMarkers {
            start,
            close: None,
            changes: Vec::new(),
        });
    }

    pub(crate) fn indent_marker(
        &mut self,
        roots: &mut Roots,
        pos: usize,
        from: i64,
        to: i64,
        tail: &mut super::marker_tail::MarkerTail,
        work: &Work,
    ) -> Result<(), ParseError> {
        if from != to && self.indent.is_some() {
            let emit = tail.record(
                self,
                *roots,
                super::marker_tail::MarkerKind::Context,
                from as usize,
                pos,
            );
            work.push(
                pos,
                &mut self.indent.as_mut().unwrap().changes,
                (self.nodes.len(), from, to, emit),
            )?;
            self.leaf(roots, LOOKAHEAD_BARRIER, pos..pos);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovered_winner_needs_a_continuous_hash_chain_and_matching_close() {
        let mut arena = TreeBuilder::for_glr(true, 0);
        arena.track_indent(0);
        let work = Work::for_test(8000);
        let mut roots = Roots::default();
        arena
            .indent_marker(&mut roots, 0, 0, 17, &mut Default::default(), &work)
            .unwrap();
        arena.leaf(&mut roots, 1, 0..2);
        let mut losing = roots;
        arena
            .indent_marker(&mut losing, 2, 17, 51, &mut Default::default(), &work)
            .unwrap();
        arena
            .indent_marker(&mut roots, 2, 17, 0, &mut Default::default(), &work)
            .unwrap();
        arena.indent.as_mut().unwrap().close = Some((2, 0));
        assert!(arena.winner_records(roots, 2, &work).unwrap().is_some());
        assert!(arena.winner_records(losing, 2, &work).unwrap().is_none());
        let mut broken = roots;
        arena
            .indent_marker(&mut broken, 2, 51, 0, &mut Default::default(), &work)
            .unwrap();
        assert!(arena.winner_records(broken, 2, &work).unwrap().is_none());
    }
}
