//! Decoration shapes and tracking in UTF-16 units. The host draws the ranges.

use codemirror_state::{
    EditError,
    utf16::{ChangeDesc, ChangeSet, RangeSet, Text, UnitRange},
};

pub use super::super::{
    MarkDecoration,
    decorations::{
        BlockPlacement, Decoration, DecorationKind, DecorationSetError, LineDecoration,
        ReplaceSpec, WidgetSpec,
    },
};

/// Validated marks, line decorations, widgets, and replacements in a lossless
/// document. Ranges may start or end between the units of a surrogate pair.
#[derive(Debug)]
pub struct DecorationSet<W = ()>(RangeSet<Decoration<W>>);

impl<W> DecorationSet<W> {
    pub const fn empty() -> Self {
        Self(RangeSet::empty())
    }

    pub fn as_range_set(&self) -> &RangeSet<Decoration<W>> {
        &self.0
    }

    /// Iterate in range order over decorations that end at or after `from`.
    pub fn iter(&self, from: usize) -> impl Iterator<Item = &UnitRange<Decoration<W>>> {
        self.0.iter(from)
    }
}

impl<W> Clone for DecorationSet<W> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<W> Default for DecorationSet<W> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<W: PartialEq> DecorationSet<W> {
    /// Check document bounds and range shapes without converting to UTF-8.
    /// With `sort` disabled, inputs must be in start and start-side order.
    pub fn new(
        text: &Text,
        ranges: Vec<UnitRange<Decoration<W>>>,
        sort: bool,
    ) -> Result<Self, DecorationSetError> {
        if ranges
            .iter()
            .any(|range| range.to > text.len() || !range.value.valid_shape(range.from, range.to))
        {
            return Err(DecorationSetError::InvalidRange);
        }
        RangeSet::of(ranges, sort).map(Self).map_err(Into::into)
    }

    /// Track ranges through an accepted edit. The edit must refer to the
    /// original document that owns these ranges.
    pub fn map(&self, edit: &ChangeSet) -> Result<Self, EditError> {
        self.map_desc(edit.desc())
    }

    /// Track ranges using only accepted change geometry. Mapping keeps
    /// each surviving decoration's instance, including its widget value.
    pub fn map_desc(&self, changes: &ChangeDesc) -> Result<Self, EditError> {
        self.0.map_desc(changes).map(Self)
    }
}
