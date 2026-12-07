use std::{borrow::Cow, ops::Range, sync::Arc};

use crate::ParseError;

/// Selected parts of one unit buffer. Positions retain gaps and count
/// from the start of the first requested range.
pub(crate) struct RangedUnits<'a> {
    source: Cow<'a, [u16]>,
    ranges: Arc<[Selection]>,
}

struct Selection {
    range: Range<usize>,
    units_before: usize,
}

impl Selection {
    fn units_end(&self) -> usize {
        self.units_before + self.range.len()
    }
}

impl<'a> RangedUnits<'a> {
    pub(crate) fn new(source: Cow<'a, [u16]>, ranges: &[Range<usize>]) -> Result<Self, ParseError> {
        let base = ranges.first().map_or(0, |range| range.start);
        let mut end = 0;
        for range in ranges {
            if range.start < end || range.start > range.end || range.end > source.len() {
                return Err(ParseError::InvalidInputRange {
                    offset: range.start,
                    end: range.end,
                });
            }
            end = range.end;
        }
        let source = match source {
            Cow::Borrowed(units) => Cow::Borrowed(&units[base..end]),
            Cow::Owned(mut units) => {
                units.truncate(end);
                units.drain(..base);
                Cow::Owned(units)
            }
        };
        let mut units_before = 0;
        Ok(Self {
            source,
            ranges: ranges
                .iter()
                .filter(|range| !range.is_empty())
                .map(|range| {
                    let selection = Selection {
                        range: range.start - base..range.end - base,
                        units_before,
                    };
                    units_before = selection.units_end();
                    selection
                })
                .collect(),
        })
    }

    pub(super) fn borrow(&self) -> RangedUnits<'_> {
        RangedUnits {
            source: Cow::Borrowed(&self.source),
            ranges: self.ranges.clone(),
        }
    }

    pub(crate) fn raw_units(&self) -> &[u16] {
        &self.source
    }

    pub(crate) fn holes(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        // Empty first or last ranges can preserve outer geometry without
        // contributing units. Include their gaps in the donor's provenance.
        let mut previous = 0;
        let end = self.len();
        self.ranges
            .iter()
            .map(|r| r.range.clone())
            .chain(std::iter::once(end..end))
            .filter_map(move |r| {
                let gap = previous..r.start;
                previous = r.end;
                (!gap.is_empty()).then_some(gap)
            })
    }

    pub(crate) fn len(&self) -> usize {
        self.source.len()
    }

    pub(crate) fn find(&self, at: usize) -> usize {
        self.ranges.partition_point(|r| r.range.end <= at)
    }

    pub(crate) fn clip(&self, at: usize) -> usize {
        self.ranges
            .get(self.find(at))
            .map_or(self.len(), |r| r.range.start.max(at))
    }

    // Both sides of a gap map to the same offset in the selected units.
    fn logical_offset(&self, at: usize) -> usize {
        self.ranges.get(self.find(at)).map_or_else(
            || self.ranges.last().map_or(0, Selection::units_end),
            |r| r.units_before + at.saturating_sub(r.range.start),
        )
    }

    pub(crate) fn selected_len(&self, span: &Range<usize>) -> usize {
        self.logical_offset(span.end) - self.logical_offset(span.start)
    }

    /// Translate a signed displacement in selected units, without visiting
    /// the gaps or walking across the intervening ranges. For a positive
    /// token end, stop at the left side of a seam. A backward end or a
    /// cursor movement lands on the right side, on the next selected unit.
    pub(super) fn relative(&self, at: usize, offset: isize, token_end: bool) -> Option<usize> {
        if offset == 0 {
            return (token_end || at < self.len()).then_some(at);
        }
        let target = self.logical_offset(at).checked_add_signed(offset)?;
        let left = token_end && offset > 0;
        let index = self
            .ranges
            .partition_point(|r| r.units_end() < target || (!left && r.units_end() == target));
        let r = self.ranges.get(index)?;
        Some(r.range.start + (target - r.units_before))
    }

    pub(super) fn is_end(&self, at: usize) -> bool {
        at == self.len()
            || self
                .ranges
                .get(self.ranges.partition_point(|r| r.range.end < at))
                .is_some_and(|r| r.range.start <= at)
    }

    pub(crate) fn read(&self, range_index: &mut usize, at: &mut usize) -> Option<u16> {
        let range = &self.ranges.get(*range_index)?.range;
        debug_assert!(range.contains(at));
        let unit = self.source[*at];
        *at += 1;
        if *at == range.end {
            *range_index += 1;
            *at = self
                .ranges
                .get(*range_index)
                .map_or(self.len(), |r| r.range.start);
        }
        Some(unit)
    }

    /// Read only the selected units of a token, without decoding them.
    /// A nonempty token starts at a selected unit.
    pub(crate) fn lexeme(&self, span: Range<usize>) -> Cow<'_, [u16]> {
        let ranges = &self.ranges[self.find(span.start)..];
        if span.is_empty() || ranges.first().is_some_and(|r| span.end <= r.range.end) {
            return Cow::Borrowed(&self.source[span]);
        }
        Cow::Owned(
            ranges
                .iter()
                .take_while(|r| r.range.start < span.end)
                .flat_map(|r| {
                    &self.source[r.range.start.max(span.start)..r.range.end.min(span.end)]
                })
                .copied()
                .collect(),
        )
    }

    pub(super) fn unit(&self, at: usize) -> Option<u16> {
        let range = &self.ranges.get(self.find(at))?.range;
        range.contains(&at).then(|| self.source[at])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexeme_drops_only_gaps_and_preserves_exact_units() {
        let source = [0, 0xd800, 0xfffd, 1, 0xdc00, 0xfffd, 2, 0];
        let selected = RangedUnits::new(Cow::Borrowed(&source), &[1..2, 3..5, 6..7]).unwrap();
        assert_eq!(selected.selected_len(&(4..5)), 0);
        for span in [0..0, 0..1, 0..2, 0..4, 0..5, 0..6, 2..4, 5..6] {
            assert_eq!(selected.selected_len(&span), selected.lexeme(span).len());
        }
        assert!(matches!(selected.lexeme(2..4), Cow::Borrowed([1, 0xdc00])));
        assert_eq!(&*selected.lexeme(0..4), &[0xd800, 1, 0xdc00]); // Ends before the gap.
        assert_eq!(&*selected.lexeme(0..5), &[0xd800, 1, 0xdc00]); // Ends after the gap.
        assert_eq!(&*selected.lexeme(0..6), &[0xd800, 1, 0xdc00, 2]);
    }
}
