use super::{ChangeDesc, EditError, Positions, RangeSet, RangeTouch, RangeValue, point_threshold};
use crate::{
    MapMode, RangeComparator,
    range_set::{
        chunks::shared_chunks_when,
        cursor::Cursor,
        spans::{Differences, SpanCursor},
    },
};

impl<T: RangeValue + Clone> RangeSet<T> {
    /// Report range, point and boundary changes in new-document Number coordinates.
    pub fn compare(
        old: &[&Self],
        new: &[&Self],
        diff: &ChangeDesc,
        visitor: &mut impl RangeComparator<T, f64>,
        min_point_size: Option<f64>,
    ) -> Result<(), EditError> {
        let positions = Positions::new(
            old.iter()
                .chain(new)
                .flat_map(|s| s.positions.0.iter().copied())
                .collect(),
        )?;
        let min = point_threshold(min_point_size);
        let ranked = |sets: &[&Self]| {
            sets.iter()
                .map(|s| s.rerank(&positions, min_point_size))
                .filter(|s| {
                    s.layers
                        .first()
                        .is_some_and(|l| l.max_point > Some(0) || l.max_point >= min)
                })
                .collect::<Vec<_>>()
        };
        let (old, new) = (ranked(old), ranked(new));
        let (old, new) = (
            old.iter().collect::<Vec<_>>(),
            new.iter().collect::<Vec<_>>(),
        );
        let shared = shared_chunks_when(&old, &new, |at, base, end| {
            let (a, b) = (positions.get(at), positions.get(base));
            let len = positions.get(end) - b;
            diff.map_pos(a, -1., MapMode::Simple) == Ok(Some(b))
                && diff.touches_range(a, a + len) == RangeTouch::None
        });
        let mut a = SpanCursor::new(Cursor::new(&old, Some(&shared), min));
        let mut b = SpanCursor::new(Cursor::new(&new, Some(&shared), min));
        for (start_a, start_b, len) in diff
            .gaps()
            .chain((diff.is_empty() && diff.length() == 0.).then_some((0., 0., 0.)))
        {
            if !len.is_finite() || len < 0. || !(start_b + len).is_finite() {
                return Err(EditError::InvalidRange);
            }
            a.goto(positions.rank(start_a));
            b.goto(positions.rank(start_b));
            let mut pos = start_b;
            let mut delta = Differences::new();
            loop {
                let edge = |end: Option<(usize, i32)>, shift| {
                    end.map(|(p, s)| (positions.get(p) + shift, s))
                };
                let ea = edge(a.end, start_b - start_a);
                let eb = edge(b.end, 0.);
                let order = match (ea, eb) {
                    (Some(x), Some(y)) => x.partial_cmp(&y).ok_or(EditError::InvalidRange)?,
                    _ => eb.is_some().cmp(&ea.is_some()),
                };
                let end = if order.is_lt() { ea } else { eb };
                let limit = start_b + len;
                let clipped = end.map_or(limit, |(p, _)| p.min(limit));
                delta.report(&a, &b, pos, clipped, visitor);
                delta.boundary = a.point.is_none()
                    && b.point.is_none()
                    && clipped < limit
                    && (ea.map(|e| e.0) != eb.map(|e| e.0)
                        || a.open_end(positions.rank(clipped))
                            != b.open_end(positions.rank(clipped)));
                let Some((at, _)) = end.filter(|e| e.0 <= limit) else {
                    break;
                };
                pos = at;
                // Advance at the stored endpoint. Subtracting a shift here could
                // land before it after binary64 rounding.
                if !order.is_gt() {
                    a.next(a.end.unwrap().0);
                }
                if !order.is_lt() {
                    b.next(b.end.unwrap().0);
                }
            }
        }
        Ok(())
    }
}
