use std::ops::Range;

use crate::language::lezer::{ParseError, SyntaxTree};

/// Project exact-unit parser positions to a checked byte envelope.
pub(crate) struct UnitIndex(Vec<ScalarEnd>);

#[derive(Clone, Copy)]
struct ScalarEnd {
    byte: usize,
    unit: usize,
    pair: bool,
}

impl UnitIndex {
    pub(crate) fn new(input: &str) -> (Self, Vec<u16>) {
        let mut units = Vec::new();
        let mut wide = Vec::new();
        for (at, ch) in input.char_indices() {
            units.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
            if !ch.is_ascii() {
                wide.push(ScalarEnd {
                    byte: at + ch.len_utf8(),
                    unit: units.len(),
                    pair: ch.len_utf16() == 2,
                });
            }
        }
        (Self(wide), units)
    }

    pub(crate) fn unit_at_boundary(&self, byte: usize) -> usize {
        let index = self.0.partition_point(|end| end.byte <= byte);
        if let Some(previous) = index.checked_sub(1).map(|index| self.0[index]) {
            previous.unit + (byte - previous.byte)
        } else {
            byte
        }
    }

    fn project(
        &self,
        base: usize,
        result: Result<SyntaxTree, ParseError>,
    ) -> Result<SyntaxTree, ParseError> {
        let mut tree = result.map_err(|error| error.map_offset(|at| base + self.byte_at(at)))?;
        tree.project_glr_ranges(|at| self.byte_at(at));
        Ok(tree)
    }

    pub(crate) fn byte_at(&self, unit: usize) -> usize {
        let index = self.0.partition_point(|end| end.unit <= unit);
        if let Some(next) = self.0.get(index)
            && next.pair
            && next.unit - 1 == unit
        {
            return next.byte - 4;
        }
        if let Some(previous) = index.checked_sub(1).map(|index| self.0[index]) {
            previous.byte + (unit - previous.unit)
        } else {
            unit
        }
    }
}

pub(crate) fn parse_byte_input(
    input: &str,
    parse: impl FnOnce(&[u16]) -> Result<SyntaxTree, ParseError>,
) -> Result<SyntaxTree, ParseError> {
    let (index, units) = UnitIndex::new(input);
    index.project(0, parse(&units))
}

pub(crate) fn parse_byte_ranges(
    input: &str,
    ranges: &[Range<usize>],
    parse: impl FnOnce(&[u16], &[Range<usize>]) -> Result<SyntaxTree, ParseError>,
) -> Result<SyntaxTree, ParseError> {
    let base = ranges.first().map_or(0, |range| range.start);
    let mut end = 0;
    for range in ranges {
        if range.start < end
            || range.start > range.end
            || !input.is_char_boundary(range.start)
            || !input.is_char_boundary(range.end)
        {
            return Err(ParseError::InvalidInputRange {
                offset: range.start,
                end: range.end,
            });
        }
        end = range.end;
    }
    let (index, units) = UnitIndex::new(&input[base..end]);
    let unit_ranges = ranges
        .iter()
        .map(|range| {
            index.unit_at_boundary(range.start - base)..index.unit_at_boundary(range.end - base)
        })
        .collect::<Vec<_>>();
    index.project(base, parse(&units, &unit_ranges))
}
