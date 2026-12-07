use super::*;
use crate::language::{
    BodyFragment,
    body_fragments::{overlay_fragment_gaps, unchanged_gaps},
};

pub(super) fn mounted_fragments<'a>(
    previous: Option<(&'a MarkdownUnitSyntax, &ChangeDesc)>,
    parser: &MarkdownUnitCodeParser,
    host: &Range<usize>,
    ranges: &[Range<usize>],
    kind: MarkdownNodeKind,
) -> Vec<BodyFragment<'a>> {
    let Some((previous, changes)) = previous else {
        return Vec::new();
    };
    // findMounts calls the old tree cursor's moveTo at the new host start.
    // Fragment offsets apply to the selected mount, not to that lookup.
    let at = host.start;
    let codes = previous.code_overlays();
    let Some(prior) = codes
        .get(codes.partition_point(|c| c.0.host.end <= at))
        .map(|c| &c.0)
    else {
        return Vec::new();
    };
    // moveTo can stop at the first standalone child just after the probe
    // (e.g. a FencedCode after a packed QuoteMark in the same block).
    if prior.kind != kind
        || prior.parser != *parser
        || (prior.host.start > at
            && (previous.top_level_block_at(at) != previous.top_level_block_at(prior.host.start)
                || changes.map_pos(
                    prior.host.start,
                    Assoc::After,
                    codemirror_state::MapMode::Simple,
                ) != Some(at)))
    {
        return Vec::new();
    }
    let gaps = unchanged_gaps(changes)
        .skip_while(|(_, b, _)| b.end <= at)
        .take_while(|(_, b, _)| b.start < prior.host.end);
    overlay_fragment_gaps(&prior.tree, &prior.ranges, ranges, gaps)
}
