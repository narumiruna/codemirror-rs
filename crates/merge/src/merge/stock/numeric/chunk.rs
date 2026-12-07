use std::sync::Arc;

use super::{Change, DiffOptions, Error, max, presentable_diff, truthy};
use crate::{
    merge::{Side, diff::raw::precise},
    utf16::numeric::{ChangeDesc, Text},
};

pub type ChunkArray = Arc<[Arc<Chunk>]>;

#[derive(Clone, Debug, PartialEq)]
pub struct Chunk {
    pub changes: Arc<[Change]>,
    pub from_a: f64,
    pub to_a: f64,
    pub from_b: f64,
    pub to_b: f64,
    pub precise: bool,
}
impl Chunk {
    pub fn new(changes: Arc<[Change]>, from_a: f64, to_a: f64, from_b: f64, to_b: f64) -> Self {
        Self {
            changes,
            from_a,
            to_a,
            from_b,
            to_b,
            precise: true,
        }
    }
    pub fn end_a(&self) -> f64 {
        max(self.from_a, self.to_a - 1.)
    }
    pub fn end_b(&self) -> f64 {
        max(self.from_b, self.to_b - 1.)
    }
    pub fn offset(self: &Arc<Self>, a: f64, b: f64) -> Arc<Self> {
        if !truthy(a) && !truthy(b) {
            return self.clone();
        }
        Arc::new(Self {
            from_a: self.from_a + a,
            to_a: self.to_a + a,
            from_b: self.from_b + b,
            to_b: self.to_b + b,
            ..(**self).clone()
        })
    }
    pub fn build(a: &Text, b: &Text, options: &DiffOptions<'_>) -> Result<ChunkArray, Error> {
        let changes = presentable_diff(
            &a.slice_string(0., None, &[10]),
            &b.slice_string(0., None, &[10]),
            options,
        )?;
        let mut out = Vec::new();
        group(&mut out, changes, [a, b], [0.; 2])?;
        Ok(out.into())
    }
    fn starts(&self) -> [f64; 2] {
        [self.from_a, self.from_b]
    }
    fn ends(&self) -> [f64; 2] {
        [self.to_a, self.to_b]
    }
    pub fn update_a(
        old: &ChunkArray,
        a: &Text,
        b: &Text,
        changes: &ChangeDesc,
        options: &DiffOptions<'_>,
    ) -> Result<ChunkArray, Error> {
        update(old, [a, b], Side::A, changes, options)
    }
    pub fn update_b(
        old: &ChunkArray,
        a: &Text,
        b: &Text,
        changes: &ChangeDesc,
        options: &DiffOptions<'_>,
    ) -> Result<ChunkArray, Error> {
        update(old, [a, b], Side::B, changes, options)
    }
}

fn group(
    out: &mut Vec<Arc<Chunk>>,
    changes: Vec<Change>,
    [a, b]: [&Text; 2],
    [x, y]: [f64; 2],
) -> Result<(), Error> {
    let start = |c: &Change| -> Result<_, Error> {
        let (p, q) = (c.from_a + x, c.from_b + y);
        let (l, r) = (a.line_at(p)?, b.line_at(q)?);
        Ok(
            if l.to == p && r.to == q && p < a.length() && q < b.length() {
                [p + 1., q + 1.]
            } else {
                [l.from, r.from]
            },
        )
    };
    let end = |c: &Change| -> Result<_, Error> {
        let (p, q) = (c.to_a + x, c.to_b + y);
        let (l, r) = (a.line_at(p)?, b.line_at(q)?);
        Ok(if l.from == p && r.from == q {
            [p, q]
        } else {
            [l.to + 1., r.to + 1.]
        })
    };
    let mut changes = changes.into_iter().peekable();
    while let Some(c) = changes.next() {
        let [p, q] = start(&c)?;
        let mut to = end(&c)?;
        let relative = |c: Change| c.offset(-p + x, Some(-q + y));
        let mut list = vec![relative(c)];
        while let Some(next) = changes.peek() {
            let [l, r] = start(next)?;
            if l > to[0] + 1. && r > to[1] + 1. {
                break;
            }
            to = end(next)?;
            list.push(relative(changes.next().unwrap()));
        }
        out.push(Arc::new(Chunk {
            changes: list.into(),
            from_a: p,
            to_a: max(p, to[0]),
            from_b: q,
            to_b: max(q, to[1]),
            precise: precise(),
        }));
    }
    Ok(())
}

fn anchor(old: &ChunkArray, side: usize, pos: f64, start: bool) -> [f64; 2] {
    let (mut lo, mut hi) = (0, old.len());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let c = &old[mid];
        if c.starts()[side] > pos {
            hi = mid;
        } else if c.ends()[side] <= pos {
            lo = mid + 1;
        } else {
            return if start { c.starts() } else { c.ends() };
        }
    }
    let prev = lo.checked_sub(1).map_or([0.; 2], |i| old[i].ends());
    let delta = pos - prev[side];
    prev.map(|p| p + delta)
}

struct Window {
    from: [f64; 2],
    to: [f64; 2],
    delta: [f64; 2],
}
fn update(
    old: &ChunkArray,
    docs: [&Text; 2],
    side: Side,
    changes: &ChangeDesc,
    options: &DiffOptions<'_>,
) -> Result<ChunkArray, Error> {
    let side = usize::from(side == Side::B);
    let mut lengths = docs.map(Text::length);
    lengths[side] = changes.length();
    let mut windows: Vec<Window> = vec![];
    for (before, after) in changes.changed_ranges(false) {
        let from = if before.start > 1000. {
            anchor(old, side, before.start - 1000., true)
        } else {
            [0.; 2]
        };
        let to = if before.end < lengths[side] - 1000. {
            anchor(old, side, before.end + 1000., false)
        } else {
            lengths
        };
        let delta = (after.end - after.start) - (before.end - before.start);
        if let Some(last) = windows.last_mut()
            && last.to[0] >= from[0]
        {
            last.to = to;
            last.delta[side] += delta;
        } else {
            let mut window = Window {
                from,
                to,
                delta: [0.; 2],
            };
            window.delta[side] = delta;
            windows.push(window);
        }
    }
    if windows.is_empty() {
        return Ok(old.clone());
    }
    let mut out = vec![];
    let mut rest = old.iter().peekable();
    let mut off = [0.; 2];
    for w in windows {
        let from = [0, 1].map(|j| w.from[j] + off[j]);
        // Do not invert the comparisons: NaN > x and NaN <= x are both false.
        while let Some(c) =
            rest.next_if(|c| !(c.to_a + off[0] > from[0] || c.to_b + off[1] > from[1]))
        {
            out.push(c.offset(off[0], off[1]));
        }
        let to = [0, 1].map(|j| w.to[j] + off[j] + w.delta[j]);
        let [a, b] = [0, 1].map(|j| docs[j].slice_string(from[j], Some(to[j]), &[10]));
        group(&mut out, presentable_diff(&a, &b, options)?, docs, from)?;
        off = [0, 1].map(|j| off[j] + w.delta[j]);
        while rest
            .next_if(|c| !(c.from_a + off[0] > to[0] && c.from_b + off[1] > to[1]))
            .is_some()
        {}
    }
    out.extend(rest.map(|c| c.offset(off[0], off[1])));
    Ok(out.into())
}
