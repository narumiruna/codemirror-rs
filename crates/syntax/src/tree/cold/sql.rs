//! Physical SQL repeat boundaries. A reused buffer stays opaque. Only the
//! same-term grouping above those buffers is needed by `balanceRange`.
use std::{collections::HashMap, ops::Range};

use super::{Body, Builder, Frame, Layout, ParseError, Record, SyntaxTree, Work};
use crate::tree::sql::{SCRIPT, proxy_term};

// Only non-zero hashes and physical imports need storage. A balanced Tree
// takes its hash from its first Tree child, including a reused donor Tree.
#[derive(Clone, Copy, Debug)]
pub(super) enum HashSource {
    Hash(i64),
    Import { term: u16, start: usize, len: usize },
}
#[derive(Default, Debug)]
pub(super) struct Hashes(HashMap<usize, HashSource>);
impl Hashes {
    pub(super) fn set(&mut self, id: usize, hash: i64) {
        if hash != 0 {
            self.insert(id, HashSource::Hash(hash));
        }
    }
    pub(super) fn insert(&mut self, id: usize, source: HashSource) {
        self.0.insert(id, source);
    }
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(super) fn source(&self, id: usize) -> Option<HashSource> {
        self.0.get(&id).copied()
    }
}

pub(in crate::tree) struct Repeat<'a> {
    pub id: usize,
    pub term: u16,
    pub span: Range<usize>,
    pub records: Range<usize>,
    pub ahead: usize,
    pub parts: &'a [usize],
}

impl Layout {
    pub(in crate::tree) fn sql_hash(
        &self,
        id: usize,
        grafts: &crate::tree::sql::Grafts,
    ) -> Option<i64> {
        match self.sql_hashes.source(id) {
            None => Some(0),
            Some(HashSource::Hash(hash)) => Some(hash),
            Some(HashSource::Import { term, start, len }) => grafts.context_hash(start, term, len),
        }
    }
    pub(in crate::tree) fn named_trees(
        &self,
    ) -> impl Iterator<Item = (u16, usize, usize, usize, usize)> {
        self.objects
            .iter()
            .enumerate()
            .filter_map(|(id, o)| match o.body {
                Body::Tree { term, ahead, .. } if term < self.named => {
                    Some((term as u16, o.start, o.end, ahead, id))
                }
                _ => None,
            })
    }

    /// Walk reachable objects in the same postorder as the named publisher.
    pub(in crate::tree) fn repeats(&self, mut visit: impl FnMut(Repeat<'_>)) {
        let mut count = 0;
        let mut todo = vec![(self.root, None)];
        while let Some((id, base)) = todo.pop() {
            let o = &self.objects[id];
            match (&o.body, base) {
                (Body::Tree { term, .. }, Some(_)) if *term < self.named => count += 1,
                (
                    Body::Tree {
                        term,
                        ahead,
                        children,
                    },
                    Some(base),
                ) => visit(Repeat {
                    id,
                    term: *term as u16,
                    span: o.start..o.end,
                    records: base..count,
                    ahead: *ahead,
                    parts: if o.weight > 1 { children } else { &[] },
                }),
                (Body::Tree { children, .. }, None) => {
                    todo.push((id, Some(count)));
                    todo.extend(children.iter().rev().map(|&child| (child, None)));
                }
                (Body::Buffer(rows), _) => {
                    count += rows
                        .iter()
                        .filter(|r| usize::from(r[0]) < self.named)
                        .count()
                }
            }
        }
    }

    pub(in crate::tree) fn buffers(&self) -> impl Iterator<Item = Range<usize>> {
        self.objects.iter().filter_map(|o| {
            matches!(&o.body,Body::Buffer(b) if !b.is_empty()).then_some(o.start..o.end)
        })
    }
}

impl SyntaxTree {
    /// Keep packed offsets, absolute Tree spans and lookahead in the same
    /// byte coordinates as the published nodes. A read of half a surrogate
    /// pair depends on that entire scalar in a UTF-8 document.
    pub(crate) fn project_sql_bytes(
        &mut self,
        source: &str,
        work: &Work,
    ) -> Result<(), ParseError> {
        let mut layout = self.cold_layout.take();
        work.spend(source.len(), source.len() + 1)?;
        let mut ends = Vec::with_capacity(source.len() + 1);
        ends.push(0);
        for (i, ch) in source.char_indices() {
            ends.extend(std::iter::repeat_n(i + ch.len_utf8(), ch.len_utf16()));
        }
        let at = |unit: usize| {
            ends.get(unit)
                .copied()
                .unwrap_or_else(|| source.len() + unit - (ends.len() - 1))
        };
        self.project_glr_ranges(at);
        if let Some(l) = &mut layout {
            for o in &mut l.objects {
                work.spend(source.len(), 1)?;
                match &mut o.body {
                    Body::Tree { ahead, .. } => *ahead = at(*ahead),
                    Body::Buffer(rows) => {
                        work.spend(source.len(), rows.len())?;
                        for row in rows {
                            for offset in &mut row[1..3] {
                                let Ok(bytes) =
                                    u16::try_from(at(o.start + usize::from(*offset)) - at(o.start))
                                else {
                                    return Ok(());
                                };
                                *offset = bytes;
                            }
                        }
                    }
                }
                o.start = at(o.start);
                o.end = at(o.end);
            }
        }
        self.cold_layout = layout;
        Ok(())
    }
}

impl Builder<'_> {
    pub(super) fn sql_group(
        &mut self,
        frame: &mut Frame,
        root: Record,
        size: usize,
    ) -> Result<(), ParseError> {
        let term = root.id % 64;
        if frame.record.id == term && term >= self.named {
            if frame.group_start < frame.children.len() {
                self.repeat_leaf(frame, root.end)?;
            }
            frame.group_start = frame.children.len() + 1;
            frame.group_end = root.start;
            frame.group_ahead = self.ahead;
        }
        let mut ready = Vec::<(usize, usize)>::new();
        for i in self.pos - size..self.pos {
            let r = self.read(i + 1)?;
            let ahead = r.end.saturating_add(r.id / 64);
            let start = i + 1 - r.sql_size().expect("SQL physical group");
            let node = if start == i {
                let marker = self.tree(usize::from(SCRIPT), r.start, r.start, vec![], 0)?;
                let proxy = self.tree(
                    usize::from(proxy_term(term as u16)),
                    r.start,
                    r.end,
                    vec![marker],
                    ahead,
                )?;
                if term >= self.named {
                    self.tree(term, r.start, r.end, vec![proxy], ahead)?
                } else {
                    proxy
                }
            } else {
                let mut children = Vec::new();
                while ready.last().is_some_and(|(lo, _)| *lo >= start) {
                    self.push(&mut children, ready.pop().unwrap().1)?;
                }
                children.reverse();
                self.tree(term, r.start, r.end, children, ahead)?
            };
            self.sql_hashes.insert(
                node,
                HashSource::Import {
                    term: term as u16,
                    start: r.start,
                    len: r.end - r.start,
                },
            );
            self.push(&mut ready, (start, node))?;
        }
        debug_assert_eq!(ready.len(), 1);
        self.push(&mut frame.children, ready[0].1)
    }
}
