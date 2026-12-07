use super::{Change, DiffOptions, Side, presentable_diff};
use crate::merge::Utf16Chunk;
use crate::merge::{Utf16DiffChange, diff::raw::precise, utf16_chunk::group_lines};
use crate::{
    EditError,
    utf16::{ChangeDesc, Text},
};
use std::{collections::HashMap, sync::Arc};

/// The array and its members each have an observable identity.
pub type ChunkArray = Arc<[Arc<Chunk>]>;

/// Unchecked public Chunk value. Only the line grouping operations look up editor positions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub changes: Arc<[Change]>,
    pub from_a: i64,
    pub to_a: i64,
    pub from_b: i64,
    pub to_b: i64,
    pub precise: bool,
}
impl Chunk {
    pub fn new(changes: Arc<[Change]>, from_a: i64, to_a: i64, from_b: i64, to_b: i64) -> Self {
        Self {
            changes,
            from_a,
            to_a,
            from_b,
            to_b,
            precise: true,
        }
    }
    pub(super) fn range(&self, side: Side) -> std::ops::Range<i64> {
        match side {
            Side::A => self.from_a..self.to_a,
            Side::B => self.from_b..self.to_b,
        }
    }
    pub fn end_a(&self) -> i64 {
        self.from_a.max(self.to_a.saturating_sub(1))
    }
    pub fn end_b(&self) -> i64 {
        self.from_b.max(self.to_b.saturating_sub(1))
    }
    pub fn offset(self: &Arc<Self>, a: i64, b: i64) -> Arc<Self> {
        if a == 0 && b == 0 {
            return self.clone();
        }
        Arc::new(Self {
            from_a: self.from_a.saturating_add(a),
            to_a: self.to_a.saturating_add(a),
            from_b: self.from_b.saturating_add(b),
            to_b: self.to_b.saturating_add(b),
            ..(**self).clone()
        })
    }
    pub fn build(a: &Text, b: &Text, opts: &DiffOptions<'_>) -> Result<ChunkArray, EditError> {
        Ok(group(
            [a, b],
            presentable_diff(&a.to_units(), &b.to_units(), opts),
            [0, 0],
        )?
        .into())
    }

    pub fn update_a(
        chunks: &ChunkArray,
        a: &Text,
        b: &Text,
        changes: &ChangeDesc,
        opts: &DiffOptions<'_>,
    ) -> Result<ChunkArray, EditError> {
        Self::update(chunks, [a, b], Side::A, changes, opts)
    }
    pub fn update_b(
        chunks: &ChunkArray,
        a: &Text,
        b: &Text,
        changes: &ChangeDesc,
        opts: &DiffOptions<'_>,
    ) -> Result<ChunkArray, EditError> {
        Self::update(chunks, [a, b], Side::B, changes, opts)
    }

    /// Incremental stock update. An empty description returns the input array itself.
    pub fn update(
        chunks: &ChunkArray,
        docs: [&Text; 2],
        side: Side,
        changes: &ChangeDesc,
        opts: &DiffOptions<'_>,
    ) -> Result<ChunkArray, EditError> {
        if changes.is_empty() {
            return Ok(chunks.clone());
        }
        let i = usize::from(side == Side::B);
        let mut lengths = docs.map(|d| d.len() as i64);
        lengths[i] = changes.length() as i64;
        let anchor = |pos: i64, start: bool| {
            let (mut lo, mut hi) = (0, chunks.len());
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let ch = &chunks[mid];
                // Test the start first. A public constructor may have reversed bounds.
                if ch.starts()[i] > pos {
                    hi = mid;
                } else if ch.ends()[i] <= pos {
                    lo = mid + 1;
                } else {
                    return if start { ch.starts() } else { ch.ends() };
                }
            }
            let prev = lo.checked_sub(1).map_or([0; 2], |j| chunks[j].ends());
            prev.map(|p| p.saturating_add(pos.saturating_sub(prev[i])))
        };
        let mut windows: Vec<([i64; 2], [i64; 2], i64)> = vec![];
        for (old, new) in changes.changed_range_groups() {
            let from = if old.start > 1000 {
                anchor(old.start as i64 - 1000, true)
            } else {
                [0; 2]
            };
            let to = if (old.end as i64) < lengths[i] - 1000 {
                anchor(old.end as i64 + 1000, false)
            } else {
                lengths
            };
            let delta = new.len() as i64 - old.len() as i64;
            if let Some(last) = windows.last_mut()
                && last.1[0] >= from[0]
            {
                last.1 = to;
                last.2 += delta
            } else {
                windows.push((from, to, delta))
            }
        }
        let mut remaining = chunks.iter().peekable();
        let mut result = vec![];
        let mut offsets = [0; 2];
        for (mut from, mut to, delta) in windows {
            while let Some(ch) = remaining.next_if(|c| c.to_a <= from[0] && c.to_b <= from[1]) {
                result.push(ch.offset(offsets[0], offsets[1]));
            }
            let old_to = to;
            from[i] = from[i].saturating_add(offsets[i]);
            offsets[i] += delta;
            to[i] = to[i].saturating_add(offsets[i]);
            let units = |j: usize| {
                let len = docs[j].len() as i64;
                let lo = from[j].clamp(0, len);
                docs[j].slice_units(lo as usize..to[j].clamp(lo, len) as usize, &[10])
            };
            result.extend(group(
                docs,
                presentable_diff(&units(0)?, &units(1)?, opts),
                from,
            )?);
            while remaining
                .next_if(|c| c.from_a <= old_to[0] || c.from_b <= old_to[1])
                .is_some()
            {}
        }
        result.extend(remaining.map(|ch| ch.offset(offsets[0], offsets[1])));
        Ok(result.into())
    }
    fn starts(&self) -> [i64; 2] {
        [self.from_a, self.from_b]
    }
    fn ends(&self) -> [i64; 2] {
        [self.to_a, self.to_b]
    }
}
fn group(
    [a, b]: [&Text; 2],
    changes: Vec<Change>,
    [x, y]: [i64; 2],
) -> Result<Vec<Arc<Chunk>>, EditError> {
    let pos = |n: i64, doc: &Text| {
        usize::try_from(n)
            .ok()
            .filter(|p| *p <= doc.len())
            .ok_or(EditError::InvalidRange)
    };
    let changes = changes
        .into_iter()
        .map(|c| {
            let c = c.offset(x, y);
            Ok(Utf16DiffChange {
                a: pos(c.from_a, a)?..pos(c.to_a, a)?,
                b: pos(c.from_b, b)?..pos(c.to_b, b)?,
            })
        })
        .collect::<Result<Vec<_>, EditError>>()?;
    Ok(group_lines(a, b, &changes, |a, b, changes| {
        let [from_a, to_a, from_b, to_b] = [a.start, a.end, b.start, b.end].map(|p| p as i64);
        Arc::new(Chunk {
            from_a,
            to_a,
            from_b,
            to_b,
            precise: precise(),
            changes: changes
                .iter()
                .map(|c| {
                    Change::new(
                        c.a.start as i64 - from_a,
                        c.a.end as i64 - from_a,
                        c.b.start as i64 - from_b,
                        c.b.end as i64 - from_b,
                    )
                })
                .collect(),
        })
    }))
}

// Preserve descriptor identity across stock edit windows. No document lookup
// is valid here: the original and public chunk records can disagree.
pub(in crate::merge) fn descriptors(
    raw: &ChunkArray,
    old: &[Arc<Chunk>],
    previous: &[Utf16Chunk],
) -> Option<Arc<[Utf16Chunk]>> {
    let prior: HashMap<_, _> = old
        .iter()
        .map(|c| Arc::as_ptr(&c.changes))
        .zip(previous)
        .collect();
    raw.iter()
        .map(|c| Utf16Chunk::descriptor(c, prior.get(&Arc::as_ptr(&c.changes)).copied()))
        .collect()
}

// Reuse by the checked change-list identity, never by equal text or index.
pub(in crate::merge) fn publish(
    new: &[Utf16Chunk],
    old: &[Utf16Chunk],
    previous: &[Arc<Chunk>],
) -> ChunkArray {
    let key = |ch: &Utf16Chunk| Arc::as_ptr(ch.change_list());
    let old: HashMap<_, _> = old.iter().map(key).zip(previous).collect();
    new.iter()
        .map(|ch| public(ch, old.get(&key(ch)).copied()))
        .collect()
}
fn public(c: &Utf16Chunk, prior: Option<&Arc<Chunk>>) -> Arc<Chunk> {
    let a = c.range(Side::A);
    let b = c.range(Side::B);
    let [from_a, to_a, from_b, to_b] = [a.start, a.end, b.start, b.end].map(|n| n as i64);
    if let Some(prior) = prior {
        return prior.offset(from_a - prior.from_a, from_b - prior.from_b);
    }
    Arc::new(Chunk {
        from_a,
        to_a,
        from_b,
        to_b,
        precise: c.precise(),
        changes: c
            .changes()
            .iter()
            .map(|ch| {
                Change::new(
                    ch.a.start as i64,
                    ch.a.end as i64,
                    ch.b.start as i64,
                    ch.b.end as i64,
                )
            })
            .collect(),
    })
}
