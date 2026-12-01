//! Protected-range splitting follows State 6.7.6 `ChangeSet.filter`.

use std::ops::Range;

use crate::EditError;

use super::{ChangeDesc, ChangeSet, Text, push};

impl ChangeSet {
    /// Split edits at protected ranges in the original unit coordinates.
    /// Return the accepted changes and a description of the denied changes.
    /// Both use the original document length. A replacement's inserted text
    /// follows its first removed units. An insertion at a protected edge is
    /// accepted, including the shared edge of two touching ranges.
    ///
    /// Return [`EditError::InvalidRange`] for unordered, overlapping,
    /// reversed, or out-of-bounds ranges.
    pub fn filter_protected(
        &self,
        protected: &[Range<usize>],
    ) -> Result<(Self, ChangeDesc), EditError> {
        let mut previous_end = 0;
        for range in protected {
            if range.start < previous_end || range.start > range.end || range.end > self.length() {
                return Err(EditError::InvalidRange);
            }
            previous_end = range.end;
        }
        let mut blocked = protected.iter().peekable();
        let mut allowed = Vec::new();
        let mut denied = Vec::new();
        let mut position = 0;
        for (size, insert) in self.sections() {
            let end = position + size;
            let mut start = position;
            loop {
                while blocked.peek().is_some_and(|range| range.end <= start) {
                    blocked.next();
                }
                let (skip, next) = match blocked.peek() {
                    Some(range) if range.start < start || (range.start == start && size != 0) => {
                        (true, end.min(range.end))
                    }
                    Some(range) => (false, end.min(range.start)),
                    None => (false, end),
                };
                let payload = insert.map(|text| {
                    if start == position {
                        text.clone()
                    } else {
                        Text::default()
                    }
                });
                let span = next - start;
                if skip {
                    push(&mut allowed, span, None, false)?;
                    push(&mut denied, span, payload.as_ref().map(Text::len), false)?;
                } else {
                    push(&mut allowed, span, payload, false)?;
                    push(&mut denied, span, None, false)?;
                }
                if next == end {
                    break;
                }
                start = next;
            }
            position = end;
        }
        let denied = ChangeDesc::from_wire_sections(
            denied.into_iter().map(|s| (s.old, s.insert)).collect(),
        )?;
        Ok((Self::from_sections(allowed)?, denied))
    }
}
