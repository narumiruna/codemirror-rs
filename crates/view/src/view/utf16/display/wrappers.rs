//! Block wrapper ranges and their cold nesting in UTF-16 display plans.

use std::{cmp::Reverse, ops::Range, sync::LazyLock};

use codemirror_state::{
    EditError, RangeValue,
    utf16::{ChangeDesc, Facet, RangeSet, Text, UnitRange},
};

use super::DisplayBlock;
pub use crate::view::decorations::BlockWrapper;
use crate::view::decorations::DecorationSetError;

/// Block wrapper ranges in the current document's exact UTF-16 units.
#[derive(Clone, Debug, Default)]
pub struct BlockWrapperSet(RangeSet<BlockWrapper>);

impl BlockWrapperSet {
    /// Check order and bounds without converting to UTF-8. An empty range
    /// can wrap a block that starts at its position.
    pub fn new(
        text: &Text,
        ranges: Vec<UnitRange<BlockWrapper>>,
        sort: bool,
    ) -> Result<Self, DecorationSetError> {
        if ranges.iter().any(|range| range.to > text.len()) {
            return Err(DecorationSetError::InvalidRange);
        }
        RangeSet::of(ranges, sort).map(Self).map_err(Into::into)
    }

    /// Map through accepted changes to this set's document.
    pub fn map_desc(&self, changes: &ChangeDesc) -> Result<Self, EditError> {
        self.0.map_desc(changes).map(Self)
    }
}

/// Collect wrapper sets in extension precedence order. A mapped field must
/// supply sets whose ranges move with the document.
pub static BLOCK_WRAPPERS: LazyLock<Facet<BlockWrapperSet, Vec<BlockWrapperSet>>> =
    LazyLock::new(Facet::collect);

/// A wrapper fragment in opening order. `blocks` indexes the display blocks
/// the fragment encloses, independently of its source range.
#[derive(Debug)]
pub struct DisplayWrapper {
    pub blocks: Range<usize>,
    pub wrapper: BlockWrapper,
    /// Parent fragment index in this plan.
    pub parent: Option<usize>,
}

/// Project block wrappers for a cold display plan. Ranges include both ends
/// when choosing wrappers at a block start. Later sets wrap earlier sets.
/// Within one set, higher ranks wrap lower ranks.
///
/// Supply validated sets and blocks for the same current text. This does not
/// interpret wrapper attributes, reuse host elements, or compute paint.
pub fn plan_block_wrappers<W>(
    text: &Text,
    sets: &[BlockWrapperSet],
    blocks: &[DisplayBlock<W>],
) -> Result<Vec<DisplayWrapper>, EditError> {
    if sets.iter().any(|set| set.0.end() > text.len())
        || blocks
            .iter()
            .any(|block| block.range.start > block.range.end || block.range.end > text.len())
        || blocks
            .windows(2)
            .any(|pair| pair[0].range.start > pair[1].range.start)
    {
        return Err(EditError::InvalidRange);
    }
    let sets = sets.iter().map(|set| &set.0).collect::<Vec<_>>();
    let mut entries = RangeSet::iter_sets(&sets, 0).peekable();
    let mut active: Vec<(usize, &UnitRange<BlockWrapper>)> = Vec::new();
    let mut fragments: Vec<DisplayWrapper> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let key = |(set, range): &(usize, &UnitRange<BlockWrapper>)| {
        Reverse((*set, range.value.rank(), range.to))
    };
    for (index, block) in blocks.iter().enumerate() {
        let at = block.range.start;
        active.retain(|(_, range)| range.to >= at);
        while entries.peek().is_some_and(|(_, range)| range.from <= at) {
            let entry = entries.next().expect("checked entry");
            if entry.1.to >= at {
                let pos = active.partition_point(|current| key(current) <= key(&entry));
                active.insert(pos, entry);
            }
        }
        let reusable = active
            .iter()
            .zip(&open)
            .take_while(|((_, range), id)| {
                range.from < at && RangeValue::eq(&range.value, &fragments[**id].wrapper)
            })
            .count();
        open.truncate(reusable);
        for (_, range) in active.iter().skip(reusable) {
            let id = fragments.len();
            fragments.push(DisplayWrapper {
                blocks: index..index,
                wrapper: range.value.clone(),
                parent: open.last().copied(),
            });
            open.push(id);
        }
        for &id in &open {
            fragments[id].blocks.end = index + 1;
        }
    }
    Ok(fragments)
}
