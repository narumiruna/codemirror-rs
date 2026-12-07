//! Persistent marker ranges in UTF-16 coordinates.

use crate::{
    EditError, Range, RangeComparator, RangeSet as OffsetSet, RangeSetBuilder as OffsetBuilder,
    RangeSetError, RangeSetUpdate, RangeValue, SpanIterator,
};

use super::{ChangeDesc, ChangeSet};

/// A marker value and its endpoints. In a unit range set both endpoints
/// count UTF-16 units, including positions inside a surrogate pair.
pub type UnitRange<T> = Range<T>;

/// A set of possibly overlapping marker ranges in UTF-16 coordinates.
/// The set does not retain a document. Its mapping methods validate that
/// the old endpoints fit the change description before applying it.
#[derive(Clone, Debug)]
pub struct RangeSet<T>(OffsetSet<T>);

impl<T> RangeSet<T> {
    pub const fn empty() -> Self {
        Self(OffsetSet::empty())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Greatest end offset, or zero for an empty set.
    pub fn end(&self) -> usize {
        self.0.end()
    }

    /// Iterate over ranges ending at or after `from` in unit order.
    pub fn iter(&self, from: usize) -> impl Iterator<Item = &UnitRange<T>> {
        self.0.iter(from)
    }

    /// Open a seekable iterator over this set in UTF-16 coordinates.
    pub fn cursor(&self, from: usize) -> crate::RangeCursor<'_, T> {
        self.0.cursor(from)
    }

    /// Visit ranges that touch `from..=to` in layer order. Stop on `false`.
    pub fn between(&self, from: usize, to: usize, visit: impl FnMut(&UnitRange<T>) -> bool) {
        self.0.between(from, to, visit);
    }
}

impl<T> Default for RangeSet<T> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<T: RangeValue> RangeSet<T> {
    /// Build from ranges ordered by start and start side, or sort when requested.
    pub fn of(ranges: Vec<UnitRange<T>>, sort: bool) -> Result<Self, RangeSetError> {
        OffsetSet::of(ranges, sort).map(Self)
    }

    /// Iterate over several sets. Each range includes its source set index.
    pub fn iter_sets<'a>(sets: &[&'a Self], from: usize) -> crate::RangeCursor<'a, T> {
        OffsetSet::iter_sets(&offset_sets(sets), from)
    }

    /// Combine sets in order, retaining marker identities.
    pub fn join(sets: &[&Self]) -> Self
    where
        T: Clone,
    {
        Self(OffsetSet::join(&offset_sets(sets)))
    }

    /// Map every marker using these accepted changes. Return an error if
    /// an old range is outside the change set's original unit length.
    pub fn map(&self, changes: &ChangeSet) -> Result<Self, EditError>
    where
        T: Clone,
    {
        self.map_desc(changes.desc())
    }

    /// Map markers without reading any inserted text. Untouched chunks keep
    /// their identities. Deletions respect each marker's tracking mode.
    pub fn map_desc(&self, changes: &ChangeDesc) -> Result<Self, EditError>
    where
        T: Clone,
    {
        self.0.map_desc(changes.offset_description()).map(Self)
    }

    /// Add and filter markers. The update ranges and filter bounds use units.
    pub fn update(&self, update: RangeSetUpdate<'_, T>) -> Result<Self, RangeSetError>
    where
        T: Clone,
    {
        self.0.update(update).map(Self)
    }

    /// Visit spans and atomic points. All bounds and minimum sizes use units.
    pub fn spans(
        sets: &[&Self],
        from: usize,
        to: usize,
        visitor: &mut impl SpanIterator<T>,
        min_point_size: Option<usize>,
    ) -> usize {
        OffsetSet::spans(&offset_sets(sets), from, to, visitor, min_point_size)
    }

    /// Report marker differences over the unchanged parts of `changes`.
    /// Report ranges in the new document's units.
    pub fn compare(
        old_sets: &[&Self],
        new_sets: &[&Self],
        changes: &ChangeDesc,
        comparator: &mut impl RangeComparator<T>,
        min_point_size: Option<usize>,
    ) {
        OffsetSet::compare(
            &offset_sets(old_sets),
            &offset_sets(new_sets),
            changes.offset_description(),
            comparator,
            min_point_size,
        );
    }

    /// Compare point ranges using CodeMirror's range-set equality check.
    /// The default upper bound is 999,999,999 UTF-16 units.
    pub fn eq(old_sets: &[&Self], new_sets: &[&Self], from: usize, to: Option<usize>) -> bool {
        // In the pinned cursor, exhaustion and a boundary at Far compare equal.
        // Keep the native terminating traversal for explicit bounds at or beyond Far.
        const FAR: usize = 1_000_000_000;
        let to = to.unwrap_or(FAR - 1);
        OffsetSet::eq_with_terminal(
            &offset_sets(old_sets),
            &offset_sets(new_sets),
            from,
            Some(to),
            (to < FAR).then_some(FAR),
        )
    }
}

fn offset_sets<'a, T>(sets: &[&'a RangeSet<T>]) -> Vec<&'a OffsetSet<T>> {
    sets.iter().map(|set| &set.0).collect()
}

/// Build unit ranges in order of start offset and start side.
#[derive(Debug)]
pub struct RangeSetBuilder<T>(OffsetBuilder<T>);

impl<T: RangeValue> RangeSetBuilder<T> {
    pub const fn new() -> Self {
        Self(OffsetBuilder::new())
    }

    pub fn add(&mut self, from: usize, to: usize, value: T) -> Result<(), RangeSetError> {
        self.0.add(from, to, value)
    }

    pub fn push(&mut self, range: UnitRange<T>) -> Result<(), RangeSetError> {
        self.0.push(range)
    }

    pub fn finish(self) -> RangeSet<T> {
        RangeSet(self.0.finish())
    }
}

impl<T: RangeValue> Default for RangeSetBuilder<T> {
    fn default() -> Self {
        Self::new()
    }
}
