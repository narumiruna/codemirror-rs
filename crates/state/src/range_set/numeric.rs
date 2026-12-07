//! Number-coordinate marker sets. The shared layer and cursor algorithms only
//! need endpoint order; mapping operates on the original numbers, not ranks.

use super::{Range as Ranked, RangeSet as RankedSet, RangeValue, chunks::Mapping};
use crate::{Assoc, EditError, MapMode, RangeTouch, utf16::numeric::ChangeDesc};
use std::sync::Arc;

mod compare;

fn point_threshold(min: Option<f64>) -> Option<usize> {
    min.filter(|n| *n >= 0.).map(|n| if n > 0. { 2 } else { 0 })
}

/// A UTF-16 marker with fractional endpoints. These are document numbers,
/// not indices for reading a slice of native memory.
#[derive(Debug, Clone)]
pub struct Range<T> {
    pub from: f64,
    pub to: f64,
    pub value: T,
}
impl<T> Range<T> {
    pub fn new(from: f64, to: f64, value: T) -> Self {
        Self { from, to, value }
    }
}

#[derive(Debug)]
struct Positions(Vec<f64>);
impl Positions {
    fn new(mut positions: Vec<f64>) -> Result<Self, EditError> {
        if positions.iter().any(|p| !p.is_finite() || *p < 0.) {
            return Err(EditError::InvalidRange);
        }
        positions.push(0.);
        positions.sort_by(|a, b| a.partial_cmp(b).unwrap());
        positions.dedup();
        Ok(Self(positions))
    }
    // Stored endpoints have even ranks. A query between endpoints has an odd
    // rank, so inclusive and exclusive side comparisons do not round it.
    fn rank(&self, pos: f64) -> usize {
        let i = self.0.partition_point(|p| *p < pos);
        (i * 2).saturating_sub(usize::from(self.0.get(i) != Some(&pos)))
    }
    fn get(&self, rank: usize) -> f64 {
        self.0[rank / 2]
    }
    fn unpack<'a, T>(&self, r: &'a Ranked<T>) -> Range<&'a T> {
        Range::new(self.get(r.from), self.get(r.to), &r.value)
    }
}

#[derive(Debug, Clone)]
pub struct RangeSet<T> {
    positions: Arc<Positions>,
    set: Arc<RankedSet<T>>,
}
impl<T> Default for RangeSet<T> {
    fn default() -> Self {
        Self {
            positions: Arc::new(Positions(vec![0.])),
            set: Arc::new(RankedSet::empty()),
        }
    }
}
impl<T> RangeSet<T> {
    pub fn len(&self) -> usize {
        self.set.len()
    }
    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }
    pub fn end(&self) -> f64 {
        if self.is_empty() {
            0.
        } else {
            self.positions.get(self.set.end())
        }
    }
    pub fn iter(&self, from: f64) -> MarkerCursor<'_, T> {
        MarkerCursor {
            positions: &self.positions,
            cursor: self.set.cursor(self.positions.rank(from)),
        }
    }
    /// Visit ranges touching the interval, in layer order.
    pub fn between(&self, from: f64, to: f64, mut visit: impl FnMut(Range<&T>) -> bool) {
        if from <= to {
            self.set
                .between(self.positions.rank(from), self.positions.rank(to), |r| {
                    visit(self.positions.unpack(r))
                });
        }
    }
}
impl<T: RangeValue> RangeSet<T> {
    pub fn of(ranges: Vec<Range<T>>, sort: bool) -> Result<Self, EditError> {
        let positions = Positions::new(ranges.iter().flat_map(|r| [r.from, r.to]).collect())?;
        let ranked = ranges
            .into_iter()
            .map(|r| Ranked::new(positions.rank(r.from), positions.rank(r.to), r.value))
            .collect();
        let set = RankedSet::of(ranked, sort).map_err(|_| EditError::InvalidRange)?;
        Ok(Self {
            positions: Arc::new(positions),
            set: Arc::new(set),
        })
    }

    /// Map every endpoint in Number coordinates, including deletion tracking
    /// for points and both affinities at an insertion.
    pub fn map(&self, desc: &ChangeDesc) -> Result<Self, EditError>
    where
        T: Clone,
    {
        if self.end() > desc.length() {
            return Err(EditError::InvalidRange);
        }
        if self.is_empty() || desc.is_empty() {
            return Ok(self.clone());
        }
        let mut mapped = Vec::new();
        for entry in &self.set.ranges {
            for p in [entry.range.from, entry.range.to] {
                for assoc in [-1., 1.] {
                    if let Some(n) = desc.map_pos(self.positions.get(p), assoc, MapMode::Simple)? {
                        mapped.push(n);
                    }
                }
            }
        }
        // After a spill a chunk base may precede its first stored range.
        for chunk in self.set.layers.iter().flat_map(|l| &l.chunks) {
            if let Some(start) =
                desc.map_pos(self.positions.get(chunk.start), -1., MapMode::Simple)?
            {
                mapped.push(start);
            }
        }
        let positions = Positions::new(mapped)?;
        let set = self.set.map_chunks(&Remap {
            old: &self.positions,
            new: &positions,
            desc,
        });
        Ok(Self {
            set: Arc::new(set),
            positions: Arc::new(positions),
        })
    }
}
/// A predicate receives the original endpoints, not temporary sort ranks.
pub type RangeFilter<'a, T> = &'a mut dyn FnMut(Range<&T>) -> bool;

impl<T: RangeValue + Clone> RangeSet<T> {
    fn rerank(&self, target: &Positions, min: Option<f64>) -> RankedSet<T> {
        let at = |i| target.rank(self.positions.get(i));
        let mut set = (*self.set).clone();
        for entry in &mut set.ranges {
            let (a, b) = (entry.range.from, entry.range.to);
            entry.range.from = at(a);
            entry.range.to = at(b);
            if entry.point_size.is_some() {
                entry.point_size = Some(min.map_or_else(
                    || at(b) - at(a),
                    |size| {
                        let length = self.positions.get(b) - self.positions.get(a);
                        usize::from(length > 0.) + usize::from(length > 0. && length >= size)
                    },
                ));
            }
        }
        let mut next = None;
        for layer in set.layers.iter_mut().rev() {
            for c in &mut layer.chunks {
                c.start = at(c.start);
                c.max_point = c
                    .indices
                    .iter()
                    .filter_map(|&i| set.ranges[i].point_size)
                    .max();
            }
            let own = layer.chunks.iter().filter_map(|c| c.max_point).max();
            layer.max_point = if layer.joins_next { own.max(next) } else { own };
            next = layer.max_point;
        }
        set
    }

    pub fn update(
        &self,
        add: Vec<Range<T>>,
        sort: bool,
        filter: Option<RangeFilter<'_, T>>,
        bounds: Option<[f64; 2]>,
    ) -> Result<Self, EditError> {
        let positions = Positions::new(
            self.positions
                .0
                .iter()
                .copied()
                .chain(add.iter().flat_map(|r| [r.from, r.to]))
                .collect(),
        )?;
        let ranked = self.rerank(&positions, None);
        let add = add
            .into_iter()
            .map(|r| Ranked::new(positions.rank(r.from), positions.rank(r.to), r.value))
            .collect();
        let mut predicate = filter.map(|f| |r: &Ranked<T>| f(positions.unpack(r)));
        let set = ranked
            .update(super::RangeSetUpdate {
                add,
                sort,
                filter: predicate.as_mut().map(|f| f as _),
                filter_range: bounds.map(|[a, b]| positions.rank(a)..=positions.rank(b)),
            })
            .map_err(|_| EditError::InvalidRange)?;
        Ok(Self {
            set: Arc::new(set),
            positions: Arc::new(positions),
        })
    }

    pub fn join(sets: &[&Self]) -> Self {
        let positions = Positions::new(
            sets.iter()
                .flat_map(|s| s.positions.0.iter().copied())
                .collect(),
        )
        .expect("validated positions");
        let ranked: Vec<_> = sets.iter().map(|s| s.rerank(&positions, None)).collect();
        let set = RankedSet::join(&ranked.iter().collect::<Vec<_>>());
        Self {
            set: Arc::new(set),
            positions: Arc::new(positions),
        }
    }

    /// Compare point ranges and shared set identities at Number coordinates.
    pub fn eq(old: &[&Self], new: &[&Self], from: f64, to: Option<f64>) -> Result<bool, EditError> {
        const FAR: f64 = 1e9;
        let to = to.unwrap_or(FAR - 1.);
        let positions = Positions::new(
            old.iter()
                .chain(new)
                .flat_map(|s| s.positions.0.iter().copied())
                .chain([from, to, FAR])
                .collect(),
        )?;
        let a: Vec<_> = old.iter().map(|s| s.rerank(&positions, None)).collect();
        let b: Vec<_> = new.iter().map(|s| s.rerank(&positions, None)).collect();
        Ok(RankedSet::eq_with_terminal(
            &a.iter().collect::<Vec<_>>(),
            &b.iter().collect::<Vec<_>>(),
            positions.rank(from),
            Some(positions.rank(to)),
            Some(positions.rank(FAR)),
        ))
    }

    pub fn spans(
        sets: &[&Self],
        from: f64,
        to: f64,
        visitor: &mut impl SpanIterator<T>,
        min_point_size: Option<f64>,
    ) -> Result<usize, EditError> {
        let positions = Positions::new(
            sets.iter()
                .flat_map(|s| s.positions.0.iter().copied())
                .chain([from, to])
                .collect(),
        )?;
        let min_point_size = min_point_size.filter(|size| *size >= 0.);
        let ranked: Vec<_> = sets
            .iter()
            .map(|s| s.rerank(&positions, min_point_size))
            .collect();
        Ok(RankedSet::spans(
            &ranked.iter().collect::<Vec<_>>(),
            positions.rank(from),
            positions.rank(to),
            &mut SpanProjection {
                visitor,
                positions: &positions,
            },
            point_threshold(min_point_size),
        ))
    }
}
pub trait SpanIterator<T> {
    fn span(&mut self, from: f64, to: f64, active: &[&T], open_start: usize);
    fn point(
        &mut self,
        from: f64,
        to: f64,
        value: &T,
        active: &[&T],
        open_start: usize,
        index: usize,
    );
}
struct SpanProjection<'a, I> {
    visitor: &'a mut I,
    positions: &'a Positions,
}
impl<T, I: SpanIterator<T>> super::SpanIterator<T> for SpanProjection<'_, I> {
    fn span(&mut self, from: usize, to: usize, active: &[&T], open: usize) {
        self.visitor.span(
            self.positions.get(from),
            self.positions.get(to),
            active,
            open,
        );
    }
    fn point(
        &mut self,
        from: usize,
        to: usize,
        value: &T,
        active: &[&T],
        open: usize,
        index: usize,
    ) {
        self.visitor.point(
            self.positions.get(from),
            self.positions.get(to),
            value,
            active,
            open,
            index,
        );
    }
}
struct Remap<'a> {
    old: &'a Positions,
    new: &'a Positions,
    desc: &'a ChangeDesc,
}
impl Mapping for Remap<'_> {
    fn touch(&self, from: usize, to: usize) -> RangeTouch {
        self.desc
            .touches_range(self.old.get(from), self.old.get(to))
    }
    fn position(&self, at: usize, assoc: Assoc, mode: MapMode) -> Option<usize> {
        let assoc = if assoc == Assoc::Before { -1. } else { 1. };
        self.desc
            .map_pos(self.old.get(at), assoc, mode)
            .expect("validated range")
            .map(|n| self.new.rank(n))
    }
    fn untouched_position(&self, _: usize, _: usize, at: usize) -> Option<usize> {
        self.position(at, Assoc::Before, MapMode::Simple)
    }
}

/// Ordered marker construction. Finish consumes the builder.
pub struct RangeSetBuilder<T> {
    ranges: Vec<Range<T>>,
}
impl<T> Default for RangeSetBuilder<T> {
    fn default() -> Self {
        Self { ranges: Vec::new() }
    }
}
impl<T: RangeValue> RangeSetBuilder<T> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn add(&mut self, from: f64, to: f64, value: T) -> Result<(), EditError> {
        if !from.is_finite()
            || !to.is_finite()
            || from < 0.
            || to < from
            || self.ranges.last().is_some_and(|last| {
                (from, value.start_side()) < (last.from, last.value.start_side())
            })
        {
            return Err(EditError::InvalidRange);
        }
        self.ranges.push(Range::new(from, to, value));
        Ok(())
    }
    pub fn finish(self) -> RangeSet<T> {
        RangeSet::of(self.ranges, false).expect("validated builder")
    }
}

/// A seekable cursor over one marker set. Text slice cursors are separate.
pub struct MarkerCursor<'a, T> {
    positions: &'a Positions,
    cursor: crate::RangeCursor<'a, T>,
}
impl<'a, T> MarkerCursor<'a, T> {
    pub fn goto(&mut self, from: f64) {
        self.cursor.goto(self.positions.rank(from));
    }
    pub fn current(&self) -> Option<Range<&'a T>> {
        self.cursor.current().map(|(_, r)| self.positions.unpack(r))
    }
}
impl<'a, T> Iterator for MarkerCursor<'a, T> {
    type Item = Range<&'a T>;
    fn next(&mut self) -> Option<Self::Item> {
        self.cursor.next().map(|(_, r)| self.positions.unpack(r))
    }
}
