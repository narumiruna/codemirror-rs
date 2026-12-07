use std::{cmp::Reverse, ops::Range};

use crate::language::{
    HighlightContext, HighlightLayer, HighlightPaintRoot, HighlightProperties, HighlightSpan,
    HighlightTheme,
};

/// Resolve a visible text range in a mounted paint root. Include untagged gaps:
/// a scoped highlighter's `all` rule can paint them. Split at scope boundaries
/// even if the parser published a single token across the boundary.
///
/// Use the same units for every range (bytes or UTF-16 units). Supply the
/// parser's ordered, disjoint tag spans and the ranges of its syntax roots.
/// Supply each piece of a disjoint mount separately. An inner root replaces
/// its parent's scope; `None` marks an inner root with unknown identity. Do
/// not include widget labels or other text outside the syntax projection.
///
/// The result covers `visible` exactly and merges adjacent equal paint. Return
/// `None` for reversed ranges, overlapping visible tokens, or
/// partially overlapping root ranges. For equal bounds, supply the outer root
/// first. Scopes can extend beyond the viewport.
#[must_use]
pub fn highlight_runs_in_root<'a>(
    root: &HighlightPaintRoot<'_>,
    layers: &[HighlightLayer<'_>],
    appearance: HighlightTheme,
    visible: Range<usize>,
    spans: impl IntoIterator<Item = HighlightSpan<'a>>,
    scopes: impl IntoIterator<Item = (Range<usize>, Option<HighlightContext>)>,
) -> Option<Vec<(Range<usize>, HighlightProperties)>> {
    if visible.start > visible.end {
        return None;
    }
    let mut scopes = scopes.into_iter().collect::<Vec<_>>();
    if scopes.iter().any(|(r, _)| r.start > r.end) {
        return None;
    }
    scopes.retain(|(r, _)| !r.is_empty() && r.start < visible.end && visible.start < r.end);
    scopes.sort_by_key(|(r, _)| (r.start, Reverse(r.end)));
    let mut roots = scopes.into_iter().peekable();
    let mut stack: Vec<(Range<usize>, Option<HighlightContext>)> = Vec::new();
    let mut runs: Vec<(Range<usize>, HighlightProperties)> = Vec::new();
    let mut at = visible.start;
    let mut paint_to = |end, tags: &[crate::language::HighlightTag]| -> Option<()> {
        while at < end {
            // Process roots that start before the clip in original range order.
            while roots.peek().is_some_and(|(r, _)| r.start <= at) {
                let (r, context) = roots.next()?;
                while stack.last().is_some_and(|(s, _)| s.end <= r.start) {
                    stack.pop();
                }
                if stack.last().is_some_and(|(s, _)| s.end < r.end) {
                    return None;
                }
                stack.push((r, context));
            }
            while stack.last().is_some_and(|(s, _)| s.end <= at) {
                stack.pop();
            }
            let stop = roots.peek().map_or(end, |(r, _)| end.min(r.start));
            let stop = stack.last().map_or(stop, |(r, _)| stop.min(r.end));
            let context = stack.last().and_then(|(_, context)| *context);
            let style = root.highlighting_for_context(layers, tags, context, appearance);
            if let Some((r, previous)) = runs.last_mut()
                && *previous == style
            {
                r.end = stop;
            } else {
                runs.push((at..stop, style));
            }
            at = stop;
        }
        Some(())
    };
    let mut previous = visible.start;
    for span in spans {
        if span.range.start > span.range.end {
            return None;
        }
        let start = span.range.start.max(visible.start);
        let end = span.range.end.min(visible.end);
        if start >= end {
            continue;
        }
        if start < previous {
            return None;
        }
        paint_to(start, &[])?;
        paint_to(end, span.tags)?;
        previous = end;
    }
    paint_to(visible.end, &[])?;
    Some(runs)
}
