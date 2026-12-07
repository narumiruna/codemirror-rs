use super::{
    Arena, DeferredChildren, Node, ParseError, Parser, Roots, SyntaxTree, TreeBuilder, Work,
    json_recovery::Projection,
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
        projections: &mut [Option<Projection<'_>>],
        stage: impl FnOnce(
            &mut Self,
            &[DeferredChildren],
        ) -> Result<(Roots, Option<SyntaxTree>), ParseError>,
    ) -> Result<SyntaxTree, ParseError> {
        self.with_stage(|tree, live_deferred| {
            stage(tree, live_deferred).and_then(|(roots, projected)| match projected {
                Some(tree) => {
                    // The packed publisher does not project live record IDs.
                    // Do not transfer claims to it by range or shape.
                    projections.fill_with(|| None);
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
        let live_incomplete_records = self.incomplete_records;
        let live_tail = self.last_local_marker;
        let live_indent = self.indent.as_ref().map(|i| (i.changes.len(), i.close));
        let live_markers = self.physical_lookahead.as_ref().map_or(0, Vec::len);
        let live_empty = self.empty_after_lookahead.len();
        self.nodes.isolate_tail();
        self.links.isolate_tail();
        let result = stage(self, &live_deferred);
        self.nodes.restore_tail();
        self.links.restore_tail();
        self.records_repeats = live_records_repeats;
        self.incomplete_records = live_incomplete_records;
        self.empty_after_lookahead.truncate(live_empty);
        if let Some(markers) = &mut self.physical_lookahead {
            markers.truncate(live_markers);
        }
        if let (Some((len, close)), Some(i)) = (live_indent, &mut self.indent) {
            i.changes.truncate(len);
            i.close = close;
        }
        self.last_local_marker = live_tail;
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
        projections: &mut [Option<Projection<'_>>],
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
                        && (self.defer_repeats.contains(&usize::from(node.term))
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
            wast: None,
            json_recovery: None,
            go_byte_ranges: None,
        })
    }
}

impl SyntaxTree {
    /// Build a byte-coordinate view of a physical unit publication. The
    /// original tree owns the fragment receipts and remains in unit coordinates.
    #[doc(hidden)]
    pub fn projected_byte_view(&mut self, byte: impl Fn(usize) -> usize) -> Self {
        assert!(self.incremental.is_none() && self.go_byte_ranges.is_none());
        let ranges = (0..self.nodes.len())
            .map(|id| {
                let r = self.node_record(id).expect("node in arena").range();
                byte(r.start)..byte(r.end)
            })
            .collect();
        self.nodes.freeze();
        Self {
            names: self.names.clone(),
            nodes: self.nodes.clone(),
            incremental: None,
            cold_layout: None,
            wast: None,
            json_recovery: None,
            go_byte_ranges: Some(ranges),
        }
    }

    // Return the number of mapped endpoints for the output work report.
    // Physical fragments keep their unit coordinates when the caller requests bytes.
    #[doc(hidden)]
    pub fn project_glr_ranges(&mut self, original_byte: impl Fn(usize) -> usize) -> usize {
        assert!(self.incremental.is_none());
        if self.has_fragment_objects() && self.go_byte_ranges.is_none() {
            let count = self.nodes.len();
            *self = self.projected_byte_view(original_byte);
            return 2 * count;
        }
        self.discard_staged_json_closure();
        self.json_recovery = None;
        self.cold_layout = None;
        self.wast = None;
        if let Some(ranges) = &mut self.go_byte_ranges {
            for r in &mut **ranges {
                *r = original_byte(r.start)..original_byte(r.end);
            }
            return 2 * ranges.len();
        }
        let nodes = self.nodes.unshared();
        for node in nodes.iter_mut() {
            node.range = original_byte(node.range.start)..original_byte(node.range.end);
        }
        2 * nodes.len()
    }
}
