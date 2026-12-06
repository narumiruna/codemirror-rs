use super::{
    Arena, DeferredChildren, Node, ParseError, Parser, Roots, SyntaxNode, SyntaxTree, TreeBuilder,
    Work, json_recovery::Projection,
};

impl TreeBuilder {
    // Existing records stay read-only. Roll back temporary records on both
    // success and limit errors, without moving or copying the live records.
    // The callback can return an owned projection instead of copying roots.
    pub(crate) fn with_staged_output(
        &mut self,
        parser: &Parser,
        end: usize,
        work: &Work,
        projections: &mut [Option<Projection<'_>>; 2],
        stage: impl FnOnce(&mut Self) -> Result<(Roots, Option<SyntaxTree>), ParseError>,
    ) -> Result<SyntaxTree, ParseError> {
        self.with_stage(|tree, live_deferred| {
            stage(tree).and_then(|(roots, projected)| match projected {
                Some(tree) => {
                    // The packed publisher does not project live record IDs.
                    // Do not transfer claims to it by range or shape.
                    *projections = [None, None];
                    Ok(tree)
                }
                None => tree.finish_stage(parser, roots, end, work, live_deferred, projections),
            })
        })
    }

    pub(crate) fn with_cutoff_trial<T>(&mut self, trial: impl FnOnce(&mut Self) -> T) -> T {
        self.with_stage(|tree, _| trial(tree))
    }

    pub(crate) fn record_cutoff_repeats(&mut self) {
        self.records_repeats = true;
    }

    fn with_stage<T>(&mut self, stage: impl FnOnce(&mut Self, &[DeferredChildren]) -> T) -> T {
        let live_deferred = std::mem::take(&mut self.deferred);
        let live_records_repeats = self.records_repeats;
        self.nodes.isolate_tail();
        self.links.isolate_tail();
        let result = stage(self, &live_deferred);
        self.nodes.restore_tail();
        self.links.restore_tail();
        self.records_repeats = live_records_repeats;
        self.deferred = live_deferred;
        result
    }

    fn finish_stage(
        &mut self,
        parser: &Parser,
        roots: Roots,
        end: usize,
        work: &Work,
        live_deferred: &[DeferredChildren],
        projections: &mut [Option<Projection<'_>>; 2],
    ) -> Result<SyntaxTree, ParseError> {
        work.spend(end, roots.len)?;
        self.finish_root(parser, roots, end);
        enum Visit {
            Enter(usize),
            Leave(usize, usize),
        }
        let mut pending = vec![Visit::Enter(self.nodes.len() - 1)];
        let mut output = Arena::default();
        let mut children = Vec::new();
        // Visit only the selected roots and their descendants. Flatten repeat
        // groups and omit lookahead barriers without copying them into output.
        while let Some(visit) = pending.pop() {
            match visit {
                Visit::Enter(id) => {
                    let node = &self.nodes[id];
                    work.spend(end, 1 + node.children.len())?;
                    if usize::from(node.term) < parser.names.len() {
                        pending.push(Visit::Leave(id, children.len()));
                    }
                    let deferred = if live_deferred.last().is_some_and(|span| id <= span.node) {
                        live_deferred
                    } else {
                        &self.deferred
                    };
                    if node.children.is_empty()
                        && (Some(node.term) == self.defer_repeat
                            || (node.term != 0 && usize::from(node.term) < self.defer_named_below))
                        && let Some(span) = DeferredChildren::find(deferred, id, end, work)?
                    {
                        pending.extend(
                            span.reverse_children(&self.links, end, work)?
                                .map(Visit::Enter),
                        );
                    } else {
                        pending.extend(node.children.iter().rev().copied().map(Visit::Enter));
                    }
                }
                Visit::Leave(id, base) => {
                    let node = &self.nodes[id];
                    work.spend(end, 1 + children.len() - base)?;
                    let direct = children.split_off(base);
                    for projection in projections.iter_mut().flatten() {
                        projection.copy_record(id, output.len());
                    }
                    children.push(output.len());
                    output.push(Node {
                        term: node.term,
                        packed: node.packed,
                        range: node.range.clone(),
                        children: direct,
                    });
                }
            }
        }
        Ok(SyntaxTree {
            names: parser.names.clone(),
            nodes: output,
            incremental: None,
            cold_layout: None,
            json_recovery: None,
        })
    }
}

impl SyntaxTree {
    /// Remove one speculative input unit from a fresh repair tree. The
    /// verified leaf must span that unit exactly. Keep the leaf as a
    /// zero-width error and map all ranges back to the original input.
    #[doc(hidden)]
    pub fn project_missing_unit(
        &mut self,
        at: usize,
        verify: impl for<'a> FnOnce(SyntaxNode<'a>) -> Option<SyntaxNode<'a>>,
    ) -> bool {
        let Some(end) = at.checked_add(1) else {
            return false;
        };
        if self.has_incremental_state() {
            return false;
        }
        let root = self.root();
        let Some(leaf) = verify(root).filter(|leaf| {
            leaf.same_tree(root) && leaf.children().len() == 0 && leaf.range() == (at..end)
        }) else {
            return false;
        };
        let id = leaf.id;
        // The speculative layout is no longer evidence of buffer membership.
        for node in self.nodes.unshared() {
            node.packed = false;
        }
        self.nodes.unshared()[id].term = 0;
        self.project_glr_ranges(|unit| unit - usize::from(unit > at));
        true
    }

    // Staged and complete job output has no shared checkpoint blocks.
    // Return the number of mapped endpoints for the output work report.
    #[doc(hidden)]
    pub fn project_glr_ranges(&mut self, original_byte: impl Fn(usize) -> usize) -> usize {
        assert!(self.incremental.is_none());
        self.discard_staged_json_closure();
        self.json_recovery = None;
        self.cold_layout = None;
        let nodes = self.nodes.unshared();
        for node in nodes.iter_mut() {
            node.range = original_byte(node.range.start)..original_byte(node.range.end);
        }
        2 * nodes.len()
    }
}
