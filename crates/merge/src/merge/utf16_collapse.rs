use std::{collections::HashSet, ops::Range};

use codemirror_state::{
    EditError, RangeSetUpdate,
    utf16::{ChangeSet, RangeSet, Text, UnitRange},
};
use codemirror_view::view::utf16::decorations::{Decoration, ReplaceSpec};

use super::{CollapseConfig, Side, Utf16Chunk, projection::build_collapsed_ranges_by};

/// Keep the range-set storage across transactions. Flattening it after each
/// edit would change which groups can be dropped by a later covering edit.
#[derive(Clone, Debug, Default)]
pub(super) struct CollapsedRanges(RangeSet<Decoration>);

impl CollapsedRanges {
    pub(super) fn new(
        doc: &Text,
        chunks: &[Utf16Chunk],
        side: Side,
        config: CollapseConfig,
    ) -> Self {
        Self::from_ranges(doc, chunks.iter().map(|chunk| chunk.range(side)), config)
    }

    pub(super) fn from_ranges(
        doc: &Text,
        ranges: impl Iterator<Item = Range<usize>>,
        config: CollapseConfig,
    ) -> Self {
        let line_at = |at: usize| doc.line_at(at.min(doc.len())).expect("merge line").number;
        let ranges = build_collapsed_ranges_by(
            ranges,
            config,
            |start, next| line_at(start)..next.map_or_else(|| doc.line_count() + 1, line_at),
            |line| doc.line(line).expect("merge line").range,
        );
        // Track the same endpoints as a block replacement, but do not
        // install a decoration or create a widget in either editor.
        let marker = Decoration::replace(
            None,
            ReplaceSpec {
                block: true,
                ..Default::default()
            },
        );
        Self(
            RangeSet::of(
                ranges
                    .into_iter()
                    .map(|range| UnitRange::new(range.start, range.end, marker.clone()))
                    .collect(),
                false,
            )
            .expect("ordered merge ranges"),
        )
    }

    pub(super) fn ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.0.iter(0).map(|marker| marker.from..marker.to)
    }

    pub(super) fn map(&mut self, changes: &ChangeSet) -> Result<(), EditError> {
        if !self.0.is_empty() && !changes.is_empty() {
            self.0 = self.0.map(changes)?;
        }
        Ok(())
    }

    pub(super) fn expand(&mut self, start: usize) -> bool {
        if !self
            .0
            .iter(start)
            .take_while(|marker| marker.from <= start)
            .any(|marker| marker.from == start)
        {
            return false;
        }
        self.retain(|from| from != start);
        true
    }

    pub(super) fn prune(&mut self, chunks: &[Utf16Chunk], side: Side) {
        self.prune_ranges(chunks.iter().map(|chunk| chunk.range(side)));
    }

    pub(super) fn prune_ranges(&mut self, ranges: impl Iterator<Item = Range<usize>>) {
        if self.0.is_empty() {
            return;
        }
        let mut touched = HashSet::new();
        for range in ranges {
            self.0.between(range.start, range.end, |marker| {
                touched.insert(marker.from);
                true
            });
        }
        if !touched.is_empty() {
            self.retain(|from| !touched.contains(&from));
        }
    }

    fn retain(&mut self, mut keep: impl FnMut(usize) -> bool) {
        self.0 = self
            .0
            .update(RangeSetUpdate {
                filter: Some(&mut |marker| keep(marker.from)),
                ..Default::default()
            })
            .expect("filter preserves merge range order");
    }
}
