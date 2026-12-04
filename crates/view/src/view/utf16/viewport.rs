use std::ops::Range;

use codemirror_state::{
    EditError, MapMode,
    utf16::{ChangeDesc, Text},
};

use super::super::Viewport as RangeLayout;

/// A host viewport and its visible ranges in UTF-16 units. Endpoints can be
/// inside surrogate pairs. Visible ranges may omit folded or hidden text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Viewport(RangeLayout);

impl Viewport {
    pub fn new(
        text: &Text,
        interval: Range<usize>,
        visible: impl IntoIterator<Item = Range<usize>>,
    ) -> Result<Self, EditError> {
        let mut layout = RangeLayout::checked(interval, visible, |range| {
            range.start <= range.end && range.end <= text.len()
        })?;
        layout.visible.retain(|range| !range.is_empty());
        Ok(Self(layout))
    }

    /// Use the whole document until the host supplies geometry.
    pub fn complete(text: &Text) -> Self {
        let interval = 0..text.len();
        Self(RangeLayout {
            visible: (!interval.is_empty())
                .then(|| interval.clone())
                .into_iter()
                .collect(),
            interval,
        })
    }

    pub fn interval(&self) -> Range<usize> {
        self.0.interval()
    }

    pub fn visible_ranges(&self) -> &[Range<usize>] {
        self.0.visible_ranges()
    }

    pub(super) fn validate(&self, text: &Text) -> Result<(), EditError> {
        if self.interval().end <= text.len() {
            Ok(())
        } else {
            Err(EditError::InvalidRange)
        }
    }

    pub(super) fn map(&self, changes: &ChangeDesc) -> Self {
        let mut mapped = self
            .0
            .map_with(|pos, assoc| changes.map_pos(pos, assoc, MapMode::Simple));
        if changes.length() == 0 && self.0.visible.is_empty() && !mapped.interval.is_empty() {
            mapped.visible.push(mapped.interval.clone());
        }
        mapped.visible.retain(|range| !range.is_empty());
        Self(mapped)
    }

    pub(super) fn moved_from(&self, previous: &Self, changes: &ChangeDesc) -> bool {
        self.0.moved_from(&previous.0, |pos, assoc| {
            changes.map_pos(pos, assoc, MapMode::Simple)
        })
    }
}
