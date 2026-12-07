use std::ops::Range;

use codemirror_state::{Assoc, MapMode, utf16::ChangeDesc};

use super::FrontmatterMount;
pub use crate::language::BodyFragment;
use crate::language::body_fragments::unchanged_gaps;

pub(super) fn body_fragments<'a>(
    old: &'a FrontmatterMount,
    body: &Range<usize>,
    changes: &ChangeDesc,
) -> Vec<BodyFragment<'a>> {
    if body.is_empty()
        || old.tree.root().range() != (0..old.range.len())
        // The new body starts in what used to be wrapper or header syntax.
        || changes.map_pos(old.range.start, Assoc::Before, MapMode::Simple)
            .is_none_or(|start| start > body.start)
    {
        return Vec::new();
    }
    unchanged_gaps(changes)
        .filter_map(|(a, b, final_gap)| {
            let from = old
                .range
                .start
                .saturating_sub(a.start)
                .max(body.start.saturating_sub(b.start));
            let to = a
                .len()
                .min(old.range.end.saturating_sub(a.start))
                .min(body.end.saturating_sub(b.start));
            if from >= to {
                return None;
            }
            let old_range = a.start + from - old.range.start..a.start + to - old.range.start;
            let new_range = b.start + from..b.start + to;
            Some(BodyFragment {
                tree: &old.tree,
                open_start: a.start != 0
                    || b.start != 0
                    || old.range.start == 0
                    || old_range.start != 0,
                open_end: !final_gap || a.end <= old.range.end || old_range.end < old.range.len(),
                old_range,
                new_range,
            })
        })
        .collect()
}
