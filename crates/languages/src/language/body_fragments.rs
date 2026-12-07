use std::{ops::Range, sync::Arc};

use super::lezer::SyntaxTree;
use crate::utf16::ChangeDesc;

/// An unchanged UTF-16 span in a previous body tree and the new outer input.
#[derive(Debug)]
pub struct BodyFragment<'a> {
    pub tree: &'a Arc<SyntaxTree>,
    /// Local units in `tree`.
    pub old_range: Range<usize>,
    /// Absolute units in the new input.
    pub new_range: Range<usize>,
    /// An open edge is not a known parse boundary.
    pub open_start: bool,
    pub open_end: bool,
}

/// Rebase the outer span to the mounted root without changing its open edges.
pub(super) fn physical_gaps<'a>(
    fragments: &'a [BodyFragment<'_>],
    origin: usize,
) -> impl Iterator<Item = (codemirror_syntax::TreeFragment<'a>, [bool; 2])> {
    fragments.iter().filter_map(move |f| {
        Some((
            codemirror_syntax::TreeFragment {
                tree: f.tree.raw(),
                old_range: f.old_range.clone(),
                new_range: f.new_range.start.checked_sub(origin)?
                    ..f.new_range.end.checked_sub(origin)?,
            },
            [f.open_start, f.open_end],
        ))
    })
}

/// `TreeFragment.applyChanges` keeps the final gap regardless of length.
pub(super) fn unchanged_gaps(
    changes: &ChangeDesc,
) -> impl Iterator<Item = (Range<usize>, Range<usize>, bool)> + '_ {
    changes.gaps().filter_map(|(a, b)| {
        let last = a.end == changes.length() && b.end == changes.new_length();
        (last || a.len() >= 128).then_some((a, b, last))
    })
}

/// A template overlay can span excluded syntax. Pass a fragment through such
/// a gap only when both the old and the new parser exclude the same units.
pub(super) fn overlay_fragments<'a>(
    tree: &'a Arc<SyntaxTree>,
    old: &[Range<usize>],
    new: &[Range<usize>],
    changes: &ChangeDesc,
) -> Vec<BodyFragment<'a>> {
    overlay_fragment_gaps(
        tree,
        old,
        new,
        unchanged_gaps(changes).take_while(|(_, b, _)| b.start < changes.length()),
    )
}

pub(super) fn overlay_fragment_gaps<'a>(
    tree: &'a Arc<SyntaxTree>,
    old: &[Range<usize>],
    new: &[Range<usize>],
    gaps: impl Iterator<Item = (Range<usize>, Range<usize>, bool)>,
) -> Vec<BodyFragment<'a>> {
    fn run(ranges: &[Range<usize>], at: usize, limit: usize) -> (bool, usize) {
        match ranges.get(ranges.partition_point(|r| r.end <= at)) {
            Some(r) if r.start <= at => (true, r.end.min(limit) - at),
            Some(r) => (false, r.start.min(limit) - at),
            None => (false, limit - at),
        }
    }
    let origin = old[0].start;
    let mut fragments = Vec::new();
    for (a, b, last) in gaps {
        let mut at = origin.max(a.start);
        // A mounted tree can stop inside its last included range. The
        // overlay span describes input, not how much syntax was published.
        let end = (origin + tree.root().range().end)
            .min(old.last().unwrap().end)
            .min(a.end);
        let mut start = at;
        while at < end {
            let mapped = b.start + (at - a.start);
            let (included, l) = run(old, at, end);
            let (now, r) = run(new, mapped, b.start + (end - a.start));
            let next = at + l.min(r);
            if included != now || next == end {
                let to = if included == now { next } else { at };
                if start < to {
                    let from_new = b.start + (start - a.start);
                    fragments.push(BodyFragment {
                        tree,
                        old_range: start - origin..to - origin,
                        new_range: from_new..from_new + (to - start),
                        open_start: a.start != 0 || b.start != 0 || start == a.start,
                        open_end: !last || to == a.end,
                    });
                }
                start = next;
            }
            at = next;
        }
    }
    fragments
}
