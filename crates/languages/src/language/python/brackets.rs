use std::ops::Range;

use crate::{
    Assoc, Text,
    language::markdown::MarkdownSourceMap,
    language_data::{NativeSyntax, SupportedDocument},
};

use super::{
    super::brackets::{
        BracketConfig, BracketDirection, BracketDirection::Forward, BracketMatch,
        BracketMatchContext, bracket_pairs, directional_bracket_near,
        directional_bracket_near_text, editor_bracket_index, match_configured_editor_text,
        match_editor_siblings, match_editor_text, match_named_siblings, named_delimiter,
    },
    PythonDocument, PythonNode, parser,
};

impl PythonDocument {
    /// Match the bracket next to `head`, preferring the bracket on the left.
    /// Marked delimiters match siblings. Other brackets match only within the
    /// same syntax type and do not match inside unparsed text. Positions and
    /// ranges use original UTF-8 bytes.
    pub fn bracket_near(&self, head: usize) -> Option<BracketMatch> {
        if !self.text.is_char_boundary(head) {
            return None;
        }
        let bytes = self.text.as_str().as_bytes();
        [head.checked_sub(1), Some(head)]
            .into_iter()
            .flatten()
            .find_map(|at| self.match_bracket(at, editor_bracket_index(*bytes.get(at)?)?))
    }

    /// Find a bracket near a UTF-8 caret with explicit matching options.
    /// Grammar delimiters and configured node names match siblings. The
    /// UTF-16 scan limit applies only to plain text fallback.
    pub fn bracket_near_with_config(
        &self,
        head: usize,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        let pairs = bracket_pairs(config);
        let lines = self.editor_lines();
        directional_bracket_near(
            self.text.as_str(),
            head,
            config.after_cursor,
            |pos, direction| {
                let node = self.resolve_bracket_at(pos, bracket_side(direction))?;
                marked_bracket(node, direction, pairs).or_else(|| {
                    match_configured_editor_text(lines, pos, direction, config, |at| {
                        self.resolve_bracket_at(at, Assoc::After)
                            .is_some_and(|candidate| candidate.data().term == node.data().term)
                    })
                })
            },
        )
    }

    /// Match in a contiguous Python mount. Marked delimiters use the child
    /// tree; plain matching uses host line chunks and tests child syntax types.
    pub(in crate::language) fn bracket_near_in_body(
        &self,
        host: &Text,
        origin: usize,
        context: &BracketMatchContext<'_>,
        head: usize,
    ) -> Option<BracketMatch> {
        let node_at = |at: usize, side| self.resolve_bracket_at(at.checked_sub(origin)?, side);
        directional_bracket_near_text(
            host,
            head,
            context.config().after_cursor,
            |pos, direction| {
                let node = node_at(pos, bracket_side(direction))?;
                match_in_host(host, context, pos, direction, node, node_at, |range| {
                    origin + range.start..origin + range.end
                })
            },
        )
    }

    fn match_bracket(&self, at: usize, index: usize) -> Option<BracketMatch> {
        let (position, side) = if index.is_multiple_of(2) {
            (at, Assoc::After)
        } else {
            (at + 1, Assoc::Before)
        };
        let node = self.resolve_bracket_at(position, side)?;
        let term = node.data().term;
        if delimiter_index(term) == Some(index) {
            let siblings = node.parent()?.children().filter_map(|sibling| {
                Some((sibling.range(), delimiter_index(sibling.data().term)?))
            });
            return Some(match_editor_siblings(node.range(), index, siblings));
        }
        let lines = self.editor_lines();
        match_editor_text(lines, at..at + 1, index, |other| {
            self.resolve_bracket_at(other, Assoc::After)
                .is_some_and(|candidate| candidate.data().term == term)
        })
    }
}

/// A Python overlay owns the probe only when the side reaches one of its
/// segments. A probe in unparsed Python text must not fall back to host syntax.
pub(in crate::language) fn markdown_bracket_probe(
    markdown: &SupportedDocument,
    context: &BracketMatchContext<'_>,
    pos: usize,
    direction: BracketDirection,
) -> Option<Option<BracketMatch>> {
    let side = bracket_side(direction);
    let (doc, map, local) = python_mount_at(markdown, pos, side)?;
    Some(doc.resolve_bracket_at(local, side).and_then(|node| {
        match_in_host(
            markdown.text(),
            context,
            pos,
            direction,
            node,
            |at, side| {
                let (doc, _, local) = python_mount_at(markdown, at, side)?;
                doc.resolve_bracket_at(local, side)
            },
            |range| {
                map.source_offset(range.start)
                    ..map.source_offset_with_side(range.end, Assoc::Before)
            },
        )
    }))
}

fn python_mount_at(
    markdown: &SupportedDocument,
    pos: usize,
    side: Assoc,
) -> Option<(&PythonDocument, MarkdownSourceMap<'_>, usize)> {
    markdown.markdown_mounts().find_map(|mount| {
        let NativeSyntax::Python(doc) = mount.syntax() else {
            return None;
        };
        let map = mount.source_map();
        let (segment, start) = map.segment_at(pos, side)?;
        Some((doc, map, start + (pos - segment.start)))
    })
}

fn match_in_host<'a>(
    host: &Text,
    context: &BracketMatchContext<'_>,
    pos: usize,
    direction: BracketDirection,
    node: PythonNode<'a>,
    node_at: impl Fn(usize, Assoc) -> Option<PythonNode<'a>>,
    to_host: impl Fn(Range<usize>) -> Range<usize>,
) -> Option<BracketMatch> {
    if let Some(hit) = marked_bracket(node, direction, bracket_pairs(context.config())) {
        return Some(BracketMatch {
            start: to_host(hit.start),
            end: hit.end.map(to_host),
            matched: hit.matched,
        });
    }
    context.scan(pos, direction, |at| {
        !host.splits_raw_crlf(at)
            && node_at(at, Assoc::After)
                .is_some_and(|candidate| candidate.data().term == node.data().term)
    })
}

fn bracket_side(direction: BracketDirection) -> Assoc {
    if direction == Forward {
        Assoc::After
    } else {
        Assoc::Before
    }
}

fn marked_bracket(
    node: PythonNode<'_>,
    direction: BracketDirection,
    pairs: &str,
) -> Option<BracketMatch> {
    std::iter::successors(Some(node), |node| node.parent()).find_map(|token| {
        if token.data().range.is_empty() {
            return None;
        }
        let expected = matching_name(token.data().term, direction, pairs)?;
        Some(match_named_siblings(
            token.range(),
            direction,
            expected,
            token.parent().into_iter().flat_map(PythonNode::children),
            |sibling| (sibling.range(), sibling.name()),
            |sibling, dir| matching_name(sibling.data().term, dir, pairs).is_some(),
        ))
    })
}

fn matching_name(term: u16, direction: BracketDirection, pairs: &str) -> Option<Option<&str>> {
    use BracketDirection::Backward;
    // The outer f-string replacement opener (term 3) has no `closedBy`.
    let mate = match (term, direction) {
        (23, Backward) => "(",
        (24, Forward) => ")",
        (54, Backward) => "[",
        (55, Forward) => "]",
        (58, Backward) => "{",
        (59, Forward) => "}",
        _ => return named_delimiter(parser::name(term), direction, pairs),
    };
    Some(Some(mate))
}

fn delimiter_index(term: u16) -> Option<usize> {
    // The six marked terms use the default bracket names. The unmarked
    // f-string replacement start is also named `{` and matches by name.
    let &[byte] = parser::name(term).as_bytes() else {
        return None;
    };
    editor_bracket_index(byte)
}
