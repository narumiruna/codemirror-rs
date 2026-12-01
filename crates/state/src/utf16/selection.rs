use crate::{Assoc, EditError, MapMode};

use super::{ChangeDesc, ChangeSet};

/// One selection range in UTF-16 units, with its direction and caret metadata.
/// Rust equality compares all stored fields, including the goal column's bits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelectionRange {
    from: usize,
    to: usize,
    inverted: bool,
    undirectional: bool,
    assoc: Option<Assoc>,
    bidi_level: Option<u8>,
    goal_column_bits: Option<u64>,
}

impl SelectionRange {
    pub fn new(anchor: usize, head: usize) -> Self {
        EditorSelection::range(anchor, head, None, None, None)
    }

    pub fn anchor(&self) -> usize {
        if self.inverted { self.to } else { self.from }
    }

    pub fn head(&self) -> usize {
        if self.inverted { self.from } else { self.to }
    }

    /// The start endpoint before applying direction. It can exceed the end
    /// endpoint when a replacement strictly covers both endpoints.
    pub fn from(&self) -> usize {
        self.from
    }

    pub fn to(&self) -> usize {
        self.to
    }

    pub fn is_empty(&self) -> bool {
        self.from == self.to
    }

    /// The side of the head this range is associated with, if set.
    pub fn assoc(&self) -> Option<Assoc> {
        self.assoc
    }

    pub fn bidi_level(&self) -> Option<u8> {
        self.bidi_level
    }

    /// The saved horizontal coordinate for vertical cursor movement, if set.
    pub fn goal_column(&self) -> Option<f64> {
        self.goal_column_bits.map(f64::from_bits)
    }

    /// Whether selection-extending commands can exchange the anchor and head.
    pub fn undirectional(&self) -> bool {
        self.undirectional
    }

    /// Map the endpoints without changing their stored metadata or direction.
    /// Use `assoc` to map carets, not the range's stored association.
    pub fn map(self, changes: &ChangeDesc, assoc: Assoc) -> Result<Self, EditError> {
        let map = |pos, assoc| {
            changes
                .map_pos(pos, assoc, MapMode::Simple)
                .ok_or(EditError::InvalidSelection)
        };
        let (from, to) = if self.is_empty() {
            let pos = map(self.from, assoc)?;
            (pos, pos)
        } else {
            (map(self.from, Assoc::After)?, map(self.to, Assoc::Before)?)
        };
        Ok(Self { from, to, ..self })
    }
}

/// A selection with one or more ranges and a primary range index.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditorSelection {
    ranges: Vec<SelectionRange>,
    main: usize,
}

impl EditorSelection {
    pub fn single(anchor: usize, head: usize) -> Self {
        Self {
            ranges: vec![SelectionRange::new(anchor, head)],
            main: 0,
        }
    }

    /// Make a cursor with optional association, bidi level, and goal column.
    /// A cursor has no association by default. Bidi levels are capped at six.
    pub fn cursor(
        pos: usize,
        assoc: Option<Assoc>,
        bidi_level: Option<u8>,
        goal_column: Option<f64>,
    ) -> SelectionRange {
        Self::range(pos, pos, goal_column, bidi_level, assoc)
    }

    /// Make a directed range. A nonempty range defaults to the side of the
    /// head toward the anchor. Bidi levels are capped at six.
    pub fn range(
        anchor: usize,
        head: usize,
        goal_column: Option<f64>,
        bidi_level: Option<u8>,
        assoc: Option<Assoc>,
    ) -> SelectionRange {
        let inverted = head < anchor;
        SelectionRange {
            from: anchor.min(head),
            to: anchor.max(head),
            inverted,
            undirectional: false,
            assoc: assoc.or(match head.cmp(&anchor) {
                std::cmp::Ordering::Less => Some(Assoc::After),
                std::cmp::Ordering::Greater => Some(Assoc::Before),
                std::cmp::Ordering::Equal => None,
            }),
            bidi_level: bidi_level.map(|level| level.min(6)),
            goal_column_bits: goal_column.map(f64::to_bits),
        }
    }

    /// Make an undirectional range with bidi level zero, without reordering
    /// the endpoints or inferring an association.
    pub fn undirectional_range(from: usize, to: usize) -> SelectionRange {
        SelectionRange {
            from,
            to,
            inverted: false,
            undirectional: true,
            assoc: None,
            bidi_level: Some(0),
            goal_column_bits: None,
        }
    }

    /// Sort and merge overlapping ranges. A caret at the end of the previous
    /// range also merges. Merges take the later range's direction and reset
    /// metadata to the defaults of a new directed range.
    pub fn new(ranges: Vec<SelectionRange>, main: usize) -> Result<Self, EditError> {
        if main >= ranges.len() {
            return Err(EditError::InvalidSelection);
        }
        let mut previous_end = 0;
        if ranges.iter().all(|range| {
            let disjoint =
                range.from > previous_end || (range.from == previous_end && !range.is_empty());
            previous_end = range.to;
            disjoint
        }) {
            return Ok(Self { ranges, main });
        }
        let mut ordered = ranges.into_iter().enumerate().collect::<Vec<_>>();
        ordered.sort_by_key(|(_, range)| range.from);
        let mut ranges: Vec<SelectionRange> = Vec::with_capacity(ordered.len());
        let mut primary = 0;
        for (index, range) in ordered {
            // If this range merges with the previous one, both use that index.
            if let Some(previous) = ranges.last_mut()
                && (range.from < previous.to || (range.is_empty() && range.from == previous.to))
            {
                let (from, to) = (previous.from, previous.to.max(range.to));
                *previous = if range.anchor() > range.head() {
                    SelectionRange::new(to, from)
                } else {
                    SelectionRange::new(from, to)
                };
            } else {
                ranges.push(range);
            }
            if index == main {
                primary = ranges.len() - 1;
            }
        }
        Ok(Self {
            ranges,
            main: primary,
        })
    }

    // The pinned JSON decoder preserves the range order without normalization.
    pub(super) fn from_wire_ranges(
        ranges: Vec<SelectionRange>,
        main: usize,
    ) -> Result<Self, EditError> {
        if main >= ranges.len() {
            return Err(EditError::InvalidSelection);
        }
        Ok(Self { ranges, main })
    }

    pub fn ranges(&self) -> &[SelectionRange] {
        &self.ranges
    }

    pub fn main_index(&self) -> usize {
        self.main
    }

    pub fn main(&self) -> SelectionRange {
        self.ranges[self.main]
    }

    /// Map through the edit. `assoc` sets the side of insertions for carets
    /// without changing stored association. Keep the mapped endpoint order
    /// when endpoints cross, then normalize as in [`Self::new`].
    pub fn map(&self, changes: &ChangeSet, assoc: Assoc) -> Result<Self, EditError> {
        self.map_desc(changes.desc(), assoc)
    }

    /// Map as in [`Self::map`], using only the edit's description.
    pub fn map_desc(&self, changes: &ChangeDesc, assoc: Assoc) -> Result<Self, EditError> {
        self.check(changes.length())?;
        if changes.is_empty() {
            return Ok(self.clone());
        }
        Self::new(
            self.ranges
                .iter()
                .map(|range| range.map(changes, assoc))
                .collect::<Result<_, _>>()?,
            self.main,
        )
    }

    pub(super) fn check(&self, length: usize) -> Result<(), EditError> {
        if self
            .ranges
            .iter()
            .any(|range| range.from.max(range.to) > length)
        {
            Err(EditError::InvalidSelection)
        } else {
            Ok(())
        }
    }

    pub(super) fn into_single(mut self) -> Self {
        if self.ranges.len() > 1 {
            self.ranges[0] = self.ranges[self.main];
            self.ranges.truncate(1);
            self.main = 0;
        }
        self
    }
}
