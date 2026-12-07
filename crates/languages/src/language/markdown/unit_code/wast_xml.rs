use super::*;
use crate::language::body_fragments::unchanged_gaps;

pub(super) fn job(
    parser: &MarkdownUnitCodeParser,
    source: &[u16],
    ranges: &[Range<usize>],
    fragments: &[crate::language::BodyFragment<'_>],
) -> Result<crate::language::lezer::LrUnitParseJob, ParseError> {
    use crate::language::{body_fragments::physical_gaps, lezer::LrUnitParseJob, wast, xml};
    let (grammar, (rows, strict), language) = match parser {
        MarkdownUnitCodeParser::Wast(p) => {
            (&*wast::MOUNT_PARSER, p.mount_config(), NativeLanguage::Wast)
        }
        MarkdownUnitCodeParser::Xml(p) => {
            (&*xml::MOUNT_PARSER, p.mount_config(), NativeLanguage::Xml)
        }
        _ => unreachable!("WAST or XML"),
    };
    let origin = ranges[0].start;
    let end = ranges.last().unwrap().end;
    let local: Vec<_> = ranges
        .iter()
        .map(|r| r.start - origin..r.end - origin)
        .collect();
    let mut session = codemirror_syntax::session::RecoveringSession::new_lr_unit_ranges(
        grammar.raw(),
        source[origin..end].to_vec(),
        &local,
        strict,
    )?;
    session.track_fragment_objects();
    session.use_mounted_fragments(physical_gaps(fragments, origin));
    Ok(LrUnitParseJob::with_session(
        session,
        end - origin,
        rows,
        language,
    ))
}

/// A closed final fragment can contain the complete outer block with only
/// one line break before it. In that case Markdown retains the original
/// mount; it does not invoke the code-language resolver again.
pub(super) fn unchanged<'a>(
    previous: Option<(&'a MarkdownUnitSyntax, &ChangeDesc)>,
    syntax: &MarkdownUnitSyntax,
    host: &Range<usize>,
    ranges: &[Range<usize>],
    kind: MarkdownNodeKind,
) -> Option<&'a CodeOverlay> {
    let (old, changes) = previous?;
    if !old.pending_code_overlays().is_empty() || host.end > syntax.coverage {
        return None;
    }
    let (outer_kind, outer) = syntax.top_level_block_at(host.start)?;
    if !matches!(
        outer_kind,
        MarkdownNodeKind::FencedCode | MarkdownNodeKind::Blockquote
    ) {
        return None;
    }
    let (a, b, _) = unchanged_gaps(changes).find(|(_, b, last)| {
        *last && b.start <= outer.start.saturating_sub(1) && outer.end <= b.end
    })?;
    let map = |r: &Range<usize>| a.start + (r.start - b.start)..a.start + (r.end - b.start);
    let mapped = map(host);
    if mapped.end > old.coverage
        || old.top_level_block_at(mapped.start) != Some((outer_kind, map(&outer)))
    {
        return None;
    }
    let codes = old.code_overlays();
    let prior = &codes
        .get(
            codes
                .binary_search_by_key(&mapped.start, |c| c.0.host.start)
                .ok()?,
        )?
        .0;
    (matches!(
        prior.parser,
        MarkdownUnitCodeParser::Xml(_)
            | MarkdownUnitCodeParser::Wast(_)
            | MarkdownUnitCodeParser::Rust(_)
    ) && prior.host == mapped
        && prior.kind == kind
        && ranges.iter().map(map).eq(prior.ranges.iter().cloned()))
    .then_some(prior)
}
