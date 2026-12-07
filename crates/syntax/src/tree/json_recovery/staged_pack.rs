//! Restricted packing of an audited JSON cutoff tape. No lookahead records,
//! deep flattening, or reused repeats. Each reuse record is opaque.

use super::{
    ARRAY, OBJECT, SyntaxTree,
    pack::{FIRST_REPEAT, Kind, LAST_REPEAT, MAX_RECORDS, Packing, Part, Record},
};
use crate::{
    Parser,
    parse::Work,
    tree::{Arena, Node, cold},
};
use std::sync::Arc;

pub(crate) const STAGED_RECORD_LIMIT: usize = MAX_RECORDS;

pub(crate) fn layout(
    tape: [&[cold::Record]; 2],
    end: usize,
    target: usize,
    reused: &[(usize, u16)],
    work: &Work,
) -> Option<Packing> {
    let len = tape[0].len() + tape[1].len();
    if len > MAX_RECORDS || target >= len || !work.try_spend(2 * len + 1) {
        return None;
    }
    let mut records = Vec::with_capacity(len);
    let mut next = 0;
    for (i, entry) in tape.into_iter().flatten().enumerate() {
        let term = reused
            .get(next)
            .filter(|(index, _)| *index == i)
            .map(|&(_, term)| term);
        let marker = term.is_some();
        if (entry.size == cold::Record::REUSE) != marker
            || entry.start > entry.end
            || entry.end > end
            || (!marker
                && (entry.id > usize::from(LAST_REPEAT) || !(1..=i + 1).contains(&entry.size)))
            || (marker && entry.id != next)
            || (i == target
                && !marker
                && entry.id != usize::from(OBJECT)
                && entry.id != usize::from(ARRAY))
        {
            return None;
        }
        next += usize::from(marker);
        records.push(Record {
            term: term.unwrap_or(entry.id as u16),
            span: entry.start..entry.end,
            size: entry.size,
        });
    }
    if next != reused.len() {
        return None;
    }
    Packing::build_with_reuse(records, end, target, reused, work)
}

impl Packing {
    pub(crate) fn publish_staged(
        &self,
        parser: &Parser,
        old: &SyntaxTree,
        selections: &[&super::Selection],
        work: &Work,
    ) -> Option<SyntaxTree> {
        let mut nodes = Arena::default();
        let mut roots = Vec::new();
        let mut shared = 0;
        publish(
            &self.root,
            &mut nodes,
            &mut roots,
            &mut shared,
            old,
            selections,
            work,
        )?;
        if shared != selections.len() || roots.as_slice() != [nodes.len() - 1] {
            return None;
        }
        Some(SyntaxTree {
            names: Arc::clone(&parser.names),
            nodes,
            incremental: None,
            cold_layout: None,
            wast: None,
            json_recovery: None,
            go_byte_ranges: None,
        })
    }
}

fn publish(
    part: &Part,
    nodes: &mut Arena<Node>,
    roots: &mut Vec<usize>,
    shared: &mut usize,
    old: &SyntaxTree,
    selections: &[&super::Selection],
    work: &Work,
) -> Option<()> {
    // The tape cap bounds all visits independently of the size of the Object.
    let end = part.span.end;
    if !work.try_spend(2) {
        return None;
    }
    if let Kind::Reused(term) = part.kind {
        let selection = selections.get(*shared)?;
        if part.span != selection.span
            || old.node_record(selection.node)?.term() != term
            || !part.children.is_empty()
        {
            return None;
        }
        // Share one closed interval in the old stage's single frozen block.
        // Charge freezing the new prefix, both block entries and their allocation.
        if !work.try_spend(10) {
            return None;
        }
        nodes.share(&old.nodes, selection.records.clone(), selection.shift);
        work.push(end, roots, nodes.len() - 1).ok()?;
        *shared += 1;
    } else if let Some(term) = part.term().filter(|&term| term < FIRST_REPEAT) {
        let mut children = Vec::new();
        for child in &part.children {
            publish(child, nodes, &mut children, shared, old, selections, work)?;
        }
        work.push(end, roots, nodes.len()).ok()?;
        nodes
            .push_metered(
                Node {
                    term,
                    packed: false,
                    range: part.span.clone(),
                    children,
                },
                end,
                work,
            )
            .ok()?;
    } else {
        for child in &part.children {
            publish(child, nodes, roots, shared, old, selections, work)?;
        }
    }
    Some(())
}
