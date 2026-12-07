//! V8's backing width can outlive a Search window. Store only its union and
//! width on the logical text node. Coordinates can be bytes or units, but
//! the short-slice decision always counts UTF-16 units.

use std::ops::Range;

pub(crate) const SHARED_SLICE: usize = 13;

#[derive(Default)]
pub(crate) struct FlatWidth {
    range: Range<usize>,
    wide: bool,
}

impl FlatWidth {
    pub(crate) fn request(
        &mut self,
        range: Range<usize>,
        shared: bool,
        visible_wide: impl FnOnce() -> bool,
        slice_width: impl Fn(Range<usize>) -> bool,
    ) -> bool {
        if self.range.start < range.end && self.range.end > range.start {
            if range.start < self.range.start {
                self.wide = self.wide || slice_width(range.start..self.range.start);
                self.range.start = range.start;
            }
            if self.range.end < range.end {
                self.wide = self.wide || slice_width(self.range.end..range.end);
                self.range.end = range.end;
            }
            self.wide && (range == self.range || shared || visible_wide())
        } else {
            self.wide = slice_width(range.clone());
            self.range = range;
            self.wide
        }
    }
}
