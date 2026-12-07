//! Standalone SQL Trees. Packed children never serve as fragment roots.
use std::{collections::HashMap, ops::Range, sync::Arc};

mod graft;
pub(crate) use graft::{Grafts, Publication, Receipt};

use super::{Arena, Node, SyntaxTree};
use crate::{Parser, external::Source};

#[derive(Debug)]
enum Saved {
    Bytes(String),
    Units(Vec<u16>),
}

#[derive(Clone, Debug)]
struct Candidate {
    term: u16,
    root_type: Option<usize>,
    hash: Option<i64>,
    span: Range<usize>,
    records: Range<usize>,
    recovered: bool,
    explicit_only: bool,
    ahead: usize,
    // Named roots in an anonymous repeat, relative to records.start.
    forest: Option<Arc<[usize]>>,
    // Direct same-term children of a balancing group, relative to this Tree.
    parts: Option<Arc<[Candidate]>>,
}

#[derive(Debug)]
struct Cache {
    names: Arc<[Box<str>]>,
    input: Saved,
    records: Arena<Node>,
    nodes: Vec<Candidate>,
    leaves: Vec<Range<usize>>,
    buffers: Vec<Range<usize>>,
}

/// Fragment evidence from a complete SQL tree in its parser's coordinates.
#[derive(Clone, Debug, Default)]
pub struct SqlFragments(Option<Arc<Cache>>);

pub type Gap = (Range<usize>, Range<usize>);

pub(crate) type RootCheck<'a> = &'a dyn Fn(u16, Option<usize>) -> bool;

fn has_units(input: &Source<'_>, range: Range<usize>, n: usize) -> bool {
    range.len() >= n
        && match input {
            Source::Bytes(text) => text
                .get(range)
                .is_some_and(|s| s.encode_utf16().take(n).count() == n),
            Source::Units(text) => range.end <= text.len(),
            Source::Ranged(_) => false,
        }
}

impl SyntaxTree {
    /// Project a wrapper result without mutating shared records or carrying
    /// cache proofs into another coordinate system. The byte facade accepts
    /// SQL trees only. The exact-unit API can publish any wrapped tree.
    #[doc(hidden)]
    pub fn sql_wrapped_bytes(
        &self,
        parser: &Parser,
        boundary: impl Fn(usize) -> Option<usize>,
    ) -> Option<Self> {
        if self.root().term() != SCRIPT || self.names != parser.names {
            return None;
        }
        let mut nodes = super::Arena::default();
        for i in 0..self.node_count() {
            let n = self.node_record(i)?;
            let r = n.range();
            if n.term() > 31 {
                return None;
            }
            nodes.push(super::Node {
                term: n.term(),
                packed: n.is_packed(),
                range: boundary(r.start)?..boundary(r.end)?,
                children: n.children().map(|c| c.record_id()).collect(),
            });
        }
        Some(Self {
            nodes,
            names: self.names.clone(),
            incremental: None,
            cold_layout: None,
            wast: None,
            json_recovery: None,
            go_byte_ranges: None,
        })
    }

    pub(crate) fn take_sql_prefix(self) -> Option<super::IncrementalOutput> {
        let mut prefix = self.incremental?;
        if prefix.prefix_nodes.is_none() {
            prefix.prefix_nodes = Some(Box::new(self.nodes.without_tail()));
        }
        Some(prefix)
    }
}

impl SqlFragments {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub(crate) fn capture(
        tree: &mut SyntaxTree,
        source: Source<'_>,
        grafts: &Grafts,
        publication: &mut Publication,
        buffer_length: usize,
    ) -> Self {
        // Take a verified standalone Tree or a named reduction larger than
        // the configured TreeBuffer cap. Do not infer packing from token count.
        let short = !has_units(&source, 0..source.len(), buffer_length.saturating_add(1));
        if short && matches!(source, Source::Bytes(_))
            || tree.root().term() != SCRIPT
            || tree.root().name() != "Script"
            || !tree.names.iter().skip(26).take(6).map(AsRef::as_ref).eq([
                "Statement",
                "CompositeIdentifier",
                "Parens",
                "Braces",
                "Brackets",
                "Statement",
            ])
            || tree.root().range() != (0..source.len())
        {
            return Self::default();
        }
        let mut physical = HashMap::new();
        if let Some(layout) = &tree.cold_layout {
            for (term, lo, hi, ahead, id) in
                layout.named_trees().filter(|n| (26..=31).contains(&n.0))
            {
                let hash = layout.sql_hash(id, grafts);
                let value = physical.entry((term, lo, hi)).or_insert((0usize, hash));
                value.0 = value.0.max(ahead.saturating_sub(hi));
                if value.1 != hash {
                    value.1 = None;
                }
            }
        }
        // A graft keeps the original records, including the physical evidence
        // of nested Trees. Do not infer this from a matching span in fresh output.
        let inherited: HashMap<_, _> = grafts
            .caches
            .iter()
            .flat_map(|(_, c)| {
                c.nodes
                    .iter()
                    .filter(|n| n.forest.is_none())
                    .map(|n| (std::ptr::from_ref(&c.records[n.records.end - 1]), n))
            })
            .collect();
        let mut nodes = std::mem::take(&mut publication.repeats);
        let mut leaves = Vec::new();
        let mut starts: Vec<(Option<usize>, bool)> = Vec::with_capacity(tree.nodes.len());
        for id in 0..tree.nodes.len() {
            let node = super::SyntaxNode { tree, id };
            let mut start = Some(id);
            let mut recovered = node.is_error();
            for child in node.children().rev() {
                // Do not include losing-branch records or reordered siblings.
                let (first, error) = starts[child.id];
                recovered |= error;
                start = start.filter(|&i| child.id + 1 == i).and(first);
            }
            starts.push((start, recovered));
            let span = node.range();
            if node.children().len() == 0 && !node.is_error() && !span.is_empty() {
                leaves.push(span.clone());
            }
            let ends_with = match node.term() {
                26 => &[13][..],         // Statement ending in ';'
                31 => &[][..],           // final Statement, only reusable in a closed EOF suffix
                27 => &[17, 18, 19][..], // CompositeIdentifier with a real final name
                28 => &[8][..],
                29 => &[10][..],
                30 => &[12][..], // Parens, Braces, Brackets
                _ => continue,
            };
            let prior = inherited.get(&std::ptr::from_ref(&tree.nodes[id]));
            let info = physical.get(&(node.term(), span.start, span.end));
            let ahead = info
                .map(|(ahead, _)| ahead)
                .or_else(|| prior.map(|c| &c.ahead));
            if let Some(start) = start
                && !node.is_packed()
                && (ahead.is_some()
                    || has_units(&source, span.clone(), buffer_length.saturating_add(1)))
            {
                // Editor receipts require a real closing token. An explicit
                // caller can also select a physical recovered reduction.
                let closed = node.children().next_back().is_some_and(|n| {
                    (ends_with.is_empty() || ends_with.contains(&n.term()))
                        && n.range().end == span.end
                        && !n.range().is_empty()
                });
                if !closed && ahead.is_none() {
                    continue;
                }
                nodes.push(Candidate {
                    explicit_only: !closed,
                    term: node.term(),
                    root_type: prior.and_then(|c| c.root_type),
                    hash: prior.map_or_else(|| info.and_then(|i| i.1), |c| c.hash),
                    span,
                    records: start..id + 1,
                    recovered,
                    ahead: ahead.copied().unwrap_or(0),
                    forest: None,
                    parts: None,
                });
            }
        }
        if let Some(layout) = &tree.cold_layout {
            // Balancing can nest repeats. Limit total sibling visits, not
            // just the number of candidates, before retaining forest roots.
            let mut budget = tree.nodes.len().saturating_mul(4);
            let mut positions = HashMap::new();
            layout.repeats(|r| {
                let super::cold::sql::Repeat {
                    id,
                    term,
                    span,
                    ahead,
                    parts,
                    records,
                } = r;
                let records = if let Some(ids) = &publication.ids {
                    // Proxy children do not form physical repeat boundaries.
                    let after = |end: usize| if end == 0 { 0 } else { ids[end - 1] + 1 };
                    after(records.start)..after(records.end)
                } else {
                    records
                };
                if records.is_empty() || span.is_empty() || !(32..=34).contains(&term) {
                    return;
                }
                let mut roots = Vec::new();
                let mut end = records.end;
                let mut recovered = false;
                while end > records.start {
                    if budget == 0 {
                        return;
                    }
                    budget -= 1;
                    let id = end - 1;
                    let (Some(lo), err) = starts[id] else {
                        return;
                    };
                    if lo < records.start {
                        return;
                    }
                    recovered |= err;
                    roots.push(id - records.start);
                    end = lo;
                }
                roots.reverse();
                let ahead = ahead.saturating_sub(span.end);
                let parts = if parts.is_empty() {
                    None
                } else {
                    let mut result = Vec::with_capacity(parts.len());
                    for id in parts {
                        let Some(&i) = positions.get(id) else {
                            return;
                        };
                        let part: &Candidate = &nodes[i];
                        if part.term != term
                            || part.span.start < span.start
                            || part.records.start < records.start
                        {
                            return;
                        }
                        let mut part = part.clone();
                        part.span = part.span.start - span.start..part.span.end - span.start;
                        part.records =
                            part.records.start - records.start..part.records.end - records.start;
                        result.push(part);
                    }
                    Some(result.into())
                };
                positions.insert(id, nodes.len());
                nodes.push(Candidate {
                    term,
                    root_type: None,
                    explicit_only: false,
                    hash: layout.sql_hash(id, grafts),
                    span,
                    records,
                    recovered,
                    ahead,
                    parts,
                    forest: Some(roots.into()),
                });
            });
        }
        if nodes.is_empty() {
            return Self::default();
        }
        // A short publication can contain a standalone Tree retained by a
        // wrapper's hard stop. It is not an automatic editor receipt.
        if short {
            for c in &mut nodes {
                c.explicit_only = true;
            }
        }
        nodes.sort_by_key(|c| {
            (
                c.span.start,
                std::cmp::Reverse(c.span.end),
                std::cmp::Reverse(c.records.len()),
                c.forest.is_none(),
                c.term,
                c.records.start,
            )
        });
        // A surviving opaque repeat also occurs in the inherited evidence.
        nodes.dedup_by(|a, b| a.term == b.term && a.span == b.span && a.records == b.records);
        leaves.sort_by_key(|l| l.start);
        let mut buffers = std::mem::take(&mut publication.buffers);
        if let Some(layout) = &tree.cold_layout {
            buffers.extend(layout.buffers());
        }
        buffers.sort_unstable_by_key(|b| b.start);
        let value = Cache {
            buffers,
            names: tree.names.clone(),
            input: match source {
                Source::Bytes(s) => Saved::Bytes(s.into_owned()),
                Source::Units(s) => Saved::Units(s.into_owned()),
                Source::Ranged(_) => unreachable!(),
            },
            records: {
                let count = tree.nodes.freeze_at(
                    nodes
                        .iter()
                        .flat_map(|c| [c.records.start, c.records.end])
                        .collect(),
                );
                tree.nodes.prefix(count)
            },
            nodes,
            leaves,
        };
        Self(Some(Arc::new(value)))
    }

    pub(crate) fn bind_types(&mut self, rows: &[usize]) {
        if let Some(cache) = self.0.as_mut().and_then(Arc::get_mut) {
            for c in &mut cache.nodes {
                if c.root_type.is_none() {
                    c.root_type = rows.get(usize::from(c.term)).copied();
                }
            }
        }
    }

    pub(crate) fn matches_units(&self, units: &[u16], (old, new): &Gap) -> bool {
        self.0.as_ref().is_some_and(|cache| {
            matches!(&cache.input, Saved::Units(saved) if saved.get(old.clone()).is_some_and(|s| Some(s) == units.get(new.clone())))
        })
    }

    pub(crate) fn select(&self, parser: &Parser, source: &Source<'_>, gaps: &[Gap]) -> Grafts {
        self.select_mapped(
            parser,
            parser.buffer_length(),
            None,
            source,
            gaps.iter().map(|g| (g, false, false, false)),
        )
    }

    pub(crate) fn select_mapped<'a>(
        &self,
        parser: &Parser,
        buffer_length: usize,
        raw_rows: Option<RootCheck<'_>>,
        source: &Source<'_>,
        gaps: impl Iterator<Item = (&'a Gap, bool, bool, bool)>,
    ) -> Grafts {
        let mut grafts = Grafts::default();
        let Some(cache) = &self.0 else {
            return grafts;
        };
        // SQL receipts contain no custom context hash or user callback proof.
        if parser.context_tracker.as_ref().is_some_and(|t| {
            raw_rows.is_none()
                || !t.deterministic
                || !(t.token_cache_ignores_context || t.cold_hash.is_some())
        }) || parser
            .tokenizers
            .iter()
            .any(|t| matches!(t,crate::Tokenizer::External(h) if !h.deterministic))
            || !Arc::ptr_eq(&parser.names, &cache.names)
            || !has_units(
                source,
                0..source.len(),
                buffer_length.saturating_mul(4).saturating_add(1),
            )
        {
            return grafts;
        }
        let (mut old_end, mut new_end) = (0, 0);
        for ((old, new), cut_left, cut_right, manual) in gaps {
            if old.start < old_end
                || new.start < new_end
                || old.len() != new.len()
                || new.end > source.len()
            {
                continue;
            }
            (old_end, new_end) = (old.end, new.end);
            let old_len = match (&cache.input, source) {
                (Saved::Bytes(a), Source::Bytes(b))
                    if a.get(old.clone())
                        .is_some_and(|s| Some(s) == b.get(new.clone())) =>
                {
                    a.len()
                }
                (Saved::Units(a), Source::Units(b))
                    if a.get(old.clone())
                        .is_some_and(|s| Some(s) == b.get(new.clone())) =>
                {
                    a.len()
                }
                _ => continue,
            };
            let open_left = cut_left || !manual && (old.start != 0 || new.start != 0);
            let open_right =
                cut_right || !manual && (old.end != old_len || new.end != source.len());
            if !manual && open_right && !has_units(source, new.clone(), 128) {
                continue;
            }
            let shift = new.start as isize - old.start as isize;
            // cutAt can move past the first non-error leaf as well as the
            // 25-unit lookahead margin. Require a whole guard leaf there.
            let left = cache
                .leaves
                .get(cache.leaves.partition_point(|l| l.start <= old.start));
            let right = cache
                .leaves
                .partition_point(|l| l.end < old.end)
                .checked_sub(1)
                .map(|i| &cache.leaves[i]);
            // FragmentCursor tests nextStart before switching fragments. A
            // visited buffer at an open cut can hide part of a shifted suffix.
            if open_right && let Some(r) = right {
                let back = |at: usize, n: usize| match &cache.input {
                    Saved::Units(_) => at.saturating_sub(n),
                    Saved::Bytes(s) => {
                        let mut left = n;
                        s[..at]
                            .char_indices()
                            .rev()
                            .find_map(|(p, c)| {
                                left = left.saturating_sub(c.len_utf16());
                                (left == 0).then_some(p)
                            })
                            .unwrap_or(0)
                    }
                };
                let cut = back(old.end, 25).min(back(r.end, 1));
                if let Some(b) = cache
                    .buffers
                    .get(cache.buffers.partition_point(|b| b.end <= cut))
                    && b.start < cut
                    && old.start <= b.start
                {
                    grafts.cut_buffers.insert(
                        b.start.wrapping_add_signed(shift),
                        (
                            cut.wrapping_add_signed(shift),
                            b.end.wrapping_add_signed(shift),
                        ),
                    );
                }
            }
            let start = cache.nodes.partition_point(|c| c.span.start < old.start);
            for c in cache.nodes[start..]
                .iter()
                .take_while(|c| c.span.start < old.end)
            {
                let lo = c.span.start.wrapping_add_signed(shift);
                let hi = c.span.end.wrapping_add_signed(shift);
                if raw_rows.is_none_or(|accept| c.hash.is_some() && accept(c.term, c.root_type))
                    && (raw_rows.is_some() || !c.explicit_only && (c.term != 31 || !open_right))
                    && c.span.end <= old.end
                    && (c.ahead == 0 || c.span.end.saturating_add(c.ahead) < old.end)
                    && (!open_left
                        || left.is_some_and(|l| l.end <= c.span.start)
                            && has_units(source, new.start..lo, 25))
                    && (!open_right
                        || right.is_some_and(|r| r.start >= c.span.end)
                            && has_units(source, hi..new.end, 25))
                {
                    grafts.available.entry(lo).or_default().push(graft::Choice {
                        candidate: c.clone(),
                        shift,
                        cache: 0,
                    });
                }
            }
        }
        if !grafts.available.is_empty() {
            grafts.caches.push((0, cache.clone()));
            grafts.group_budget = cache.nodes.len().saturating_mul(4);
        }
        grafts
    }
}

pub(in crate::tree) const SCRIPT: u16 = 25;

pub(in crate::tree) fn proxy_term(term: u16) -> u16 {
    if term >= 32 { term - 31 } else { term }
}
