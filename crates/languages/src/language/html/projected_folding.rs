use std::ops::Range;

use crate::Assoc;

use super::{
    super::{fold::fold_on_line, javascript::JavascriptNode},
    HtmlDocument, HtmlEmbeddedDocument, HtmlNode,
};

/// Compare the owners of competing folds, not their delimiter offsets.
/// The branch on the right of the line end is the first resolveStack layer.
pub(in crate::language) fn projected_html_fold(
    html: &HtmlDocument,
    source: Range<usize>,
    compact: Range<usize>,
    outer: Option<(Range<usize>, Range<usize>)>,
    to_source: impl Fn(usize, Assoc) -> Option<usize>,
) -> Option<Range<usize>> {
    let inner = inner_fold(html, source.clone(), compact.clone(), &to_source);
    let Some((outer_node, outer_fold)) = outer else {
        return inner.map(|(_, fold)| fold);
    };
    let Some((inner_node, inner_fold)) = inner else {
        return Some(outer_fold);
    };
    let html_first =
        compact.end < html.text().len() && to_source(compact.end, Assoc::After) == Some(source.end);
    let inner_first = if html_first {
        !(outer_node.start > inner_node.start || outer_node.end < inner_node.end)
    } else {
        inner_node.start > outer_node.start || inner_node.end < outer_node.end
    };
    Some(
        if (inner_first && outer_node.start >= source.start)
            || (!inner_first && inner_node.start < source.start)
        {
            outer_fold
        } else {
            inner_fold
        },
    )
}

/// Query HTML in compact bytes, but decide fold eligibility in original bytes.
fn inner_fold(
    html: &HtmlDocument,
    source: Range<usize>,
    compact: Range<usize>,
    to_source: impl Fn(usize, Assoc) -> Option<usize>,
) -> Option<(Range<usize>, Range<usize>)> {
    let span = |range: Range<usize>| {
        Some(to_source(range.start, Assoc::After)?..to_source(range.end, Assoc::Before)?)
    };
    let lift = |fold: Range<usize>| {
        let start = to_source(fold.start, Assoc::Before)?;
        let end = to_source(fold.end, Assoc::After)?;
        ((source.start..=source.end).contains(&start) && source.end < end).then_some(start..end)
    };
    if to_source(compact.end, Assoc::Before)? <= source.end
        && source.end < to_source(compact.end, Assoc::After)?
    {
        // A gap can contain the end of the line, even if the entire HTML
        // body is empty in compact text. Check covering HTML elements on the
        // left of this seam; an implicit close can also end at the seam.
        let mut node = html.root();
        loop {
            if let Some(fold) = node.fold_range().and_then(lift) {
                return Some((span(node.range())?, fold));
            }
            let Some(child) = child_before_boundary(node, compact.end) else {
                break;
            };
            node = child;
        }
    }

    let mounts = html.mounts();
    let mount = mounts.get(mounts.partition_point(|mount| mount.range().end <= compact.end));
    if let Some(mount) = mount.filter(|mount| mount.range().contains(&compact.end))
        && let HtmlEmbeddedDocument::Javascript(js) = mount.document()
    {
        if let Some(fold) = html
            .path(compact.end, Some(Assoc::After))
            .find_map(|node| Some((span(node.range())?, lift(node.fold_range()?)?)))
        {
            return Some(fold);
        }
        let offset = mount.range().start;
        let inner = js.path(compact.end - offset, Some(Assoc::After)).last()?;
        let map = |pos, side| to_source(offset + pos, side);
        let span = |node: JavascriptNode<'_>| {
            let raw = node.range();
            map(raw.start, Assoc::After)
                .zip(map(raw.end, Assoc::Before))
                .map_or(0..0, |(start, end)| start..end)
        };
        let mut owner = None;
        let fold = fold_on_line(
            std::iter::successors(Some(inner), |node| node.parent()),
            source.clone(),
            span,
            |node| {
                let fold = node.fold_range()?;
                let start_side = if node.kind().name() == "BlockComment" {
                    Assoc::Before
                } else {
                    Assoc::After
                };
                // Lezer's script delimiters span the join up to the next
                // input range. A fold after an opener uses that trailing edge.
                let fold = map(fold.start, start_side)?..map(fold.end, Assoc::After)?;
                if (source.start..=source.end).contains(&fold.start) && fold.end > source.end {
                    owner = Some(span(node));
                }
                Some(fold)
            },
        )?;
        return Some((owner?, fold));
    }

    let mut start = compact.start;
    if to_source(start, Assoc::Before)? < source.start {
        // A fold starting at this seam is on an earlier source line. Advance
        // one scalar so it cannot hide an eligible inner fold from the query.
        start += html
            .text()
            .as_str()
            .get(start..)?
            .chars()
            .next()?
            .len_utf8();
    }
    let raw = html.foldable(start, compact.end)?;
    let fold = lift(raw.clone())?;
    // A custom byte parser exposes its fold but need not expose the owning node.
    let owner = html
        .path(compact.end, Some(Assoc::After))
        .find_map(|node| {
            (node.fold_range() == Some(raw.clone()))
                .then(|| span(node.range()))
                .flatten()
        })
        .unwrap_or_else(|| fold.clone());
    Some((owner, fold))
}

fn child_before_boundary(node: HtmlNode<'_>, position: usize) -> Option<HtmlNode<'_>> {
    // Descend one path. HtmlNode's children are ordered and indexed by a slice
    // iterator, so nth does not scan siblings.
    let (mut lo, mut hi) = (0, node.children().len());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if node.children().nth(mid)?.range().end < position {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    node.children()
        .nth(lo)
        .filter(|child| child.range().start < position)
}
