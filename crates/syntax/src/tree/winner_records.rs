//! Read the physical records reachable from the winning recovery roots.
use super::{DeferredChildren, ParseError, Roots, TreeBuilder, Work, cold};

impl TreeBuilder {
    pub(crate) fn winner_records(
        &self,
        roots: Roots,
        end: usize,
        work: &Work,
    ) -> Result<Option<Vec<cold::Record>>, ParseError> {
        self.staged_winner_records(roots, end, work, &[])
    }

    pub(crate) fn staged_winner_records(
        &self,
        mut roots: Roots,
        end: usize,
        work: &Work,
        live_deferred: &[DeferredChildren],
    ) -> Result<Option<Vec<cold::Record>>, ParseError> {
        // A named tree alone cannot prove packing. The recovery arena must
        // still contain anonymous repeats, deleted tokens, and error records.
        // Never infer an omitted marker or a reused physical object.
        if !self.records_repeats || self.incomplete_records {
            return Ok(None);
        }
        enum Visit {
            Enter(usize),
            Leave(usize, usize),
        }
        let mut pending = Vec::new();
        while let Some(id) = self.pop(&mut roots) {
            work.push(end, &mut pending, Visit::Enter(id))?;
        }
        let mut records: Vec<cold::Record> = Vec::new();
        let mut hash = self.indent.as_ref().map(|i| i.start);
        let mut ahead = 0;
        while let Some(visit) = pending.pop() {
            match visit {
                Visit::Enter(id) => {
                    if self.nodes[id].term == super::LOOKAHEAD_BARRIER {
                        if let Some(i) = &self.indent {
                            work.spend(end, i.changes.len().max(1).ilog2() as usize + 1)?;
                            if let Ok(index) = i.changes.binary_search_by_key(&id, |m| m.0) {
                                let (_, before, after, emit) = i.changes[index];
                                if hash != Some(before) {
                                    return Ok(None);
                                }
                                let pos = self.nodes[id].range.start;
                                if emit {
                                    work.push(
                                        end,
                                        &mut records,
                                        cold::Record {
                                            id: before as usize,
                                            start: pos,
                                            end: pos,
                                            size: cold::Record::CONTEXT,
                                        },
                                    )?;
                                }
                                hash = Some(after);
                                continue;
                            }
                        }
                        let Some(markers) = &self.physical_lookahead else {
                            return Ok(None);
                        };
                        work.spend(end, markers.len().max(1).ilog2() as usize + 1)?;
                        let Ok(i) = markers.binary_search_by_key(&id, |m| m.0) else {
                            return Ok(None);
                        };
                        let (_, previous, next, emit) = markers[i];
                        if previous != ahead {
                            return Ok(None);
                        }
                        let pos = self.nodes[id].range.start;
                        // Consecutive setLookAhead calls update the branch even
                        // when the pin suppresses a duplicate buffer marker.
                        if !emit {
                            ahead = next;
                            continue;
                        }
                        work.push(
                            end,
                            &mut records,
                            cold::Record {
                                id: previous,
                                start: pos,
                                end: pos,
                                size: 0,
                            },
                        )?;
                        ahead = next;
                        continue;
                    }
                    if !self.physical_reuse.is_empty() {
                        work.spend(end, self.physical_reuse.len().ilog2() as usize + 1)?;
                        if let Ok(i) = self.physical_reuse.binary_search_by_key(&id, |r| r.0) {
                            let node = &self.nodes[id];
                            work.push(
                                end,
                                &mut records,
                                cold::Record {
                                    id: self.physical_reuse[i].1,
                                    start: node.range.start,
                                    end: node.range.end,
                                    size: cold::Record::REUSE,
                                },
                            )?;
                            continue;
                        }
                    }
                    if !self.sql_records.is_empty() {
                        work.spend(end, self.sql_records.len().ilog2() as usize + 1)?;
                        if let Ok(i) = self.sql_records.binary_search_by_key(&id, |r| r.0) {
                            let packet = self.sql_records[i].1.records();
                            if !self.checked_sql_record(id, *packet.last().expect("SQL root")) {
                                return Ok(None);
                            }
                            for &r in packet {
                                work.push(end, &mut records, r)?;
                            }
                            continue;
                        }
                    }
                    work.push(end, &mut pending, Visit::Leave(id, records.len()))?;
                    let node = &self.nodes[id];
                    let deferred = if live_deferred.last().is_some_and(|span| id <= span.node) {
                        live_deferred
                    } else {
                        &self.deferred
                    };
                    if let Some(span) = DeferredChildren::find(deferred, id, end, work)? {
                        for child in span.reverse_children(&self.links, end, work)? {
                            work.push(end, &mut pending, Visit::Enter(child))?;
                        }
                    } else {
                        for &child in node.children.iter().rev() {
                            work.push(end, &mut pending, Visit::Enter(child))?;
                        }
                    }
                }
                Visit::Leave(id, first) => {
                    let node = &self.nodes[id];
                    let mut size = records.len() - first + 1;
                    if size == 1 && node.range.is_empty() && !self.empty_after_lookahead.is_empty()
                    {
                        work.spend(end, self.empty_after_lookahead.len().ilog2() as usize + 1)?;
                        if self.empty_after_lookahead.binary_search(&id).is_ok() {
                            if records.last().is_none_or(|r| r.size != 0) {
                                return Ok(None);
                            }
                            size = 2;
                        }
                    }
                    work.push(
                        end,
                        &mut records,
                        cold::Record {
                            id: usize::from(node.term),
                            start: node.range.start,
                            end: node.range.end,
                            size,
                        },
                    )?;
                }
            }
        }
        if let Some(indent) = &self.indent {
            let Some((pos, final_hash)) = indent.close else {
                return Ok(None);
            };
            if hash != Some(final_hash) {
                return Ok(None);
            }
            if self.last_local_marker != Some(super::marker_tail::MarkerKind::Context) {
                // Stack.close sinks its context record before a skipped suffix.
                // A trailing error or a suffix of only markers does not move.
                let mut index = records.len();
                if pos != end
                    && records
                        .last()
                        .is_some_and(|r| r.id != 0 || r.is_marker() || r.is_reused())
                {
                    let mut move_nodes = false;
                    while index > 0 && records[index - 1].end > pos {
                        work.spend(end, 1)?;
                        index -= 1;
                        move_nodes |= !records[index].is_marker() && !records[index].is_reused();
                    }
                    if !move_nodes {
                        index = records.len();
                    }
                }
                work.spend(end, records.len() - index)?;
                work.push(
                    end,
                    &mut records,
                    cold::Record {
                        id: final_hash as usize,
                        start: pos,
                        end: pos,
                        size: cold::Record::CONTEXT,
                    },
                )?;
                records[index..].rotate_right(1);
            }
        }
        let close_ahead = if self.track_local_markers {
            self.indent.is_some()
                || self.last_local_marker != Some(super::marker_tail::MarkerKind::Lookahead)
        } else {
            records.last().is_some_and(|r| r.size != 0)
        };
        if ahead != 0 && close_ahead {
            work.push(
                end,
                &mut records,
                cold::Record {
                    id: ahead,
                    start: end,
                    end,
                    size: 0,
                },
            )?;
        }
        Ok(Some(records))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winner_keeps_deleted_tokens_merged_errors_and_skipped_siblings() {
        let mut tree = TreeBuilder::for_glr(true, 0);
        let mut roots = Roots::default();
        let before = roots;
        tree.leaf(&mut roots, 1, 0..1);
        tree.error(&mut roots, 0, 1..2, Some(2));
        tree.error(&mut roots, 0, 2..3, None);
        tree.error(&mut roots, 0, 3..3, None);
        let mut loser = roots;
        tree.error(&mut loser, 0, 3..4, Some(9));
        tree.leaf(&mut roots, 3, 4..5);
        let work = Work::for_test(1000);
        tree.reduce(&mut roots, before, 4, 0..3, 5, &work).unwrap();
        let tape = tree.winner_records(roots, 5, &work).unwrap().unwrap();
        assert_eq!(
            tape.iter()
                .map(|r| (r.id, r.start, r.end, r.size))
                .collect::<Vec<_>>(),
            [
                (1, 0, 1, 1),
                (2, 1, 2, 1),
                (0, 1, 3, 2),
                (4, 0, 3, 4),
                (3, 4, 5, 1)
            ]
        );
    }

    #[test]
    fn winner_materializes_only_reachable_deferred_repeat_children() {
        let mut tree = TreeBuilder::for_glr(true, 8);
        let mut roots = Roots::default();
        let work = Work::for_test(8000);
        let before = roots;
        for i in 0..64 {
            tree.leaf(&mut roots, 1, i..i + 1);
        }
        let mut loser = roots;
        tree.reduce(&mut loser, before, 8, 0..64, 64, &work)
            .unwrap();
        tree.reduce(&mut roots, before, 9, 0..64, 64, &work)
            .unwrap();
        assert_eq!(tree.deferred.len(), 2);
        assert!(matches!(
            tree.winner_records(roots, 64, &Work::for_test(1)),
            Err(ParseError::LimitExceeded { offset: 64 })
        ));
        let tape = tree.winner_records(roots, 64, &work).unwrap().unwrap();
        assert_eq!(tape.len(), 65);
        for (i, r) in tape[..64].iter().enumerate() {
            assert_eq!((r.id, r.start, r.end, r.size), (1, i, i + 1, 1));
        }
        assert_eq!((tape[64].id, tape[64].size), (9, 65));
        tree.lookahead_barrier(&mut roots, 64);
        assert!(tree.winner_records(roots, 64, &work).unwrap().is_none());
    }
}
