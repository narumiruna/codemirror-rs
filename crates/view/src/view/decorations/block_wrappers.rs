//! Block wrapper ranges and nesting order from `@codemirror/view` 6.44.0.
//! The host supplies block starts and uses the results when rendering.

use std::{cmp::Reverse, collections::BTreeMap, sync::LazyLock};

use crate::{
    ChangeDesc, ChangeSet, EditError, Facet, Range, RangeSet, RangeSetError, RangeValue, Text,
};

use super::DecorationSetError;

/// A rendering descriptor for a wrapper around line blocks or block widgets.
/// The tag name and literal attributes are metadata. The native view does
/// not create elements or interpret these strings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockWrapper {
    tag_name: String,
    attributes: BTreeMap<String, String>,
    rank: u8,
}

impl BlockWrapper {
    pub fn new(tag_name: impl Into<String>) -> Self {
        Self {
            tag_name: tag_name.into(),
            attributes: BTreeMap::new(),
            rank: 50,
        }
    }

    pub fn with_attributes(mut self, attributes: BTreeMap<String, String>) -> Self {
        self.attributes = attributes;
        self
    }

    /// Set the integer nesting rank within one set, clamped to `0..=100`.
    /// The default is 50. A higher rank wraps a lower one.
    pub fn with_rank(mut self, rank: i32) -> Self {
        self.rank = rank.clamp(0, 100) as u8;
        self
    }

    pub fn tag_name(&self) -> &str {
        &self.tag_name
    }

    pub fn attributes(&self) -> &BTreeMap<String, String> {
        &self.attributes
    }

    pub fn rank(&self) -> u8 {
        self.rank
    }
}

impl RangeValue for BlockWrapper {
    // A rank only changes the wrapper's nesting, not the element it describes.
    fn eq(&self, other: &Self) -> bool {
        self.tag_name == other.tag_name && self.attributes == other.attributes
    }

    fn start_side(&self) -> i32 {
        -1
    }

    fn end_side(&self) -> i32 {
        -1
    }
}

/// Validated wrapper ranges for one document snapshot.
#[derive(Clone, Debug, Default)]
pub struct BlockWrapperSet(RangeSet<BlockWrapper>);

impl BlockWrapperSet {
    /// Validate offsets, including UTF-8 boundaries. Empty ranges are valid.
    /// If `sort` is false, ranges must already be ordered by start offset.
    pub fn new(
        text: &Text,
        ranges: Vec<Range<BlockWrapper>>,
        sort: bool,
    ) -> Result<Self, DecorationSetError> {
        if ranges
            .iter()
            .any(|range| !text.is_valid_range(range.from..range.to))
        {
            return Err(DecorationSetError::InvalidRange);
        }
        RangeSet::of(ranges, sort)
            .map(Self)
            .map_err(|error| match error {
                RangeSetError::ReversedRange => DecorationSetError::InvalidRange,
                RangeSetError::UnsortedRanges => DecorationSetError::UnsortedRanges,
            })
    }

    /// Iterate in range order, including ranges that end at `from`.
    pub fn iter(&self, from: usize) -> impl Iterator<Item = &Range<BlockWrapper>> {
        self.0.iter(from)
    }

    /// Map through accepted changes for the set's document. Both edges stay
    /// before an insertion at that edge. See [`RangeSet::map`] for deletion rules.
    pub fn map(&self, changes: &ChangeSet) -> Self {
        Self(self.0.map(changes))
    }

    /// Map through accepted changes specified by lengths only, such as a
    /// [`ViewUpdate`](crate::view::ViewUpdate)'s `changes`.
    pub fn map_desc(&self, changes: &ChangeDesc) -> Result<Self, EditError> {
        self.0.map_desc(changes).map(Self)
    }
}

/// Collect state-provided wrapper sets in extension precedence order. A set
/// whose ranges change with the document should come from a mapping state
/// field, not a static input. Use [`block_wrappers_at`] for block projection.
/// The facet does not invoke viewport-dependent callbacks.
pub static BLOCK_WRAPPERS: LazyLock<Facet<BlockWrapperSet, Vec<BlockWrapperSet>>> =
    LazyLock::new(Facet::collect);

/// Read the wrappers for a host-provided block start, from outermost to
/// innermost. Supply sets for the current `text` in extension precedence order.
/// The pinned renderer includes both ends of a wrapper range, so an empty
/// range can wrap a block that starts exactly there. Later sets wrap earlier
/// sets. Within one set, higher ranks come first, then later end offsets,
/// then range order. Return [`EditError::InvalidRange`] if the start is not a
/// UTF-8 boundary in `text`. This does not find blocks or decide when adjacent
/// blocks reuse a wrapper element.
pub fn block_wrappers_at<'a>(
    text: &Text,
    sets: &'a [BlockWrapperSet],
    start: usize,
) -> Result<Vec<&'a Range<BlockWrapper>>, EditError> {
    if !text.is_char_boundary(start) {
        return Err(EditError::InvalidRange);
    }
    let sets: Vec<_> = sets.iter().map(|set| &set.0).collect();
    let mut active: Vec<_> = RangeSet::iter_sets(&sets, start)
        .take_while(|(_, range)| range.from <= start)
        .collect();
    active.sort_by_key(|(set, range)| Reverse((*set, range.value.rank, range.to)));
    Ok(active.into_iter().map(|(_, range)| range).collect())
}
