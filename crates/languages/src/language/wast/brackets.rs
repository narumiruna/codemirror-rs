use std::ops::Range;

use crate::{
    Assoc, Text, autocomplete::brackets::CloseBracketSyntax,
    language::markdown::MarkdownCodeParser, language_data::SupportedDocument,
};

use super::{
    super::brackets::{
        BracketConfig, BracketDirection,
        BracketDirection::{Backward, Forward},
        BracketMatch, BracketMatchContext, BracketMates, bracket_pairs,
        directional_bracket_near_text, editor_bracket_index, match_configured_editor_text,
        match_editor_siblings, match_editor_text, node_delimiter,
    },
    BRACKET_MATCHING_HANDLE, CLOSED_BY, WastDocument, WastNode, WastNodeKind,
};

impl WastDocument {
    /// Find a stock bracket next to this UTF-8 caret, preferring the bracket
    /// on its left. Stock parentheses match syntax siblings. The plain scan
    /// matches the same syntax type and measures normalized UTF-16 distance.
    pub fn bracket_near(&self, head: usize) -> Option<BracketMatch> {
        if !self.text.is_char_boundary(head) {
            return None;
        }
        let bytes = self.text.as_str().as_bytes();
        [head.checked_sub(1), Some(head)]
            .into_iter()
            .flatten()
            .find_map(|at| self.match_stock_bracket(at, editor_bracket_index(*bytes.get(at)?)?))
    }

    /// Find a bracket near a UTF-8 caret with explicit matching options.
    /// Marked delimiters use node props; only plain scans use the UTF-16 limit.
    pub fn bracket_near_with_config(
        &self,
        head: usize,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        self.bracket_syntax().near(head, config)
    }

    /// Match from a UTF-8 position using the specified direction. A forward
    /// probe includes the start of a handle; a backward probe includes its end.
    /// Invalid positions and positions inside a raw CRLF ending return `None`.
    /// `config.after_cursor` applies to caret queries only.
    pub fn match_bracket(
        &self,
        pos: usize,
        direction: BracketDirection,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        self.bracket_syntax().directional(pos, direction, config)
    }

    fn bracket_syntax(&self) -> BracketSyntax<'_> {
        BracketSyntax {
            text: self.text(),
            lines: self.syntax_lines(),
            root: self.root(),
        }
    }

    /// The candidate indentation gap between adjacent configured delimiters.
    /// The newline command checks the gap's whitespace and line bounds.
    pub fn bracket_gap_for_indent(&self, position: usize) -> Option<Range<usize>> {
        indentation_gap(self.root(), self.text(), position, |_| true)
    }

    /// Adapt this tree to quote input at the given byte offset in a host document.
    pub fn quote_syntax_in(&self, origin: usize) -> impl CloseBracketSyntax + '_ {
        QuoteSyntax {
            text: self.text(),
            root: self.root(),
            origin,
            through: self.text.len(),
        }
    }

    pub(super) fn resolve_at(&self, at: usize, side: Option<Assoc>) -> WastNode<'_> {
        self.root().resolve_at(at, side)
    }

    fn match_stock_bracket(&self, at: usize, index: usize) -> Option<BracketMatch> {
        let (pos, side) = if index.is_multiple_of(2) {
            (at, Assoc::After)
        } else {
            (at + 1, Assoc::Before)
        };
        let node = self.resolve_at(pos, Some(side));
        if delimiter_index(node.kind()) == Some(index) {
            let siblings = node
                .parent()?
                .children()
                .filter_map(|sibling| Some((sibling.range(), delimiter_index(sibling.kind())?)));
            return Some(match_editor_siblings(node.range(), index, siblings));
        }
        match_editor_text(self.syntax_lines(), at..at + 1, index, |other| {
            self.resolve_at(other, Some(Assoc::After)).kind() == node.kind()
        })
    }
}

pub(in crate::language) fn markdown_bracket_root(
    markdown: &SupportedDocument,
    pos: usize,
    side: Assoc,
) -> Option<WastNode<'_>> {
    markdown.markdown_mounts().find_map(|mount| {
        if !matches!(mount.code_parser(), Some(MarkdownCodeParser::Wast(_))) {
            return None;
        }
        let map = mount.source_map();
        map.segment_at(pos, side)?;
        Some(mount.wast()?.root().in_markdown(map))
    })
}

/// Only a typed WAST overlay reached on the probe's side owns the probe.
/// Marked callbacks see host ranges. Plain matching scans host line chunks
/// so the limit still counts quote prefixes and other excluded markup.
pub(in crate::language) fn markdown_bracket_probe(
    markdown: &SupportedDocument,
    context: &BracketMatchContext<'_>,
    pos: usize,
    direction: BracketDirection,
) -> Option<Option<BracketMatch>> {
    let host = markdown.text();
    let side = bracket_side(direction);
    let root = markdown_bracket_root(markdown, pos, side)?;
    if !host.is_char_boundary(pos) || host.splits_raw_crlf(pos) {
        return Some(None);
    }
    let node = root.resolve_at(pos, Some(side));
    if let Some(hit) =
        match_marked_bracket(host, node, pos, direction, bracket_pairs(context.config()))
    {
        return Some(Some(hit));
    }
    let hit = context.scan(pos, direction, |at| {
        !host.splits_raw_crlf(at)
            && !host.splits_raw_crlf(at + 1)
            && markdown_bracket_root(markdown, at, Assoc::After).is_some_and(|root| {
                let candidate = root.resolve_at(at, Some(Assoc::After));
                std::ptr::eq(candidate.node_type(), node.node_type())
            })
    });
    Some(hit.filter(|hit| {
        valid_range(host, &hit.start) && hit.end.as_ref().is_none_or(|end| valid_range(host, end))
    }))
}

pub(super) fn indentation_gap(
    root: WastNode<'_>,
    text: &Text,
    at: usize,
    covers: impl Fn(usize) -> bool,
) -> Option<Range<usize>> {
    if !covers(at) || !text.is_char_boundary(at) || text.splits_raw_crlf(at) {
        return None;
    }
    let node = root.resolve_at(at, None);
    let before = node
        .children()
        .rev()
        .find(|child| child.range().start < at)?;
    let after = node.children().find(|child| child.range().end > at)?;
    let gap = before.range().end..after.range().start;
    let closers = before.prop(&CLOSED_BY)?;
    (gap.start <= at
        && at <= gap.end
        && covers(after.range().end)
        && closers.iter().any(|name| name == after.node_type().name()))
    .then_some(gap)
}

pub(super) struct BracketSyntax<'a> {
    pub(super) text: &'a Text,
    pub(super) lines: &'a Text,
    pub(super) root: WastNode<'a>,
}

impl BracketSyntax<'_> {
    pub(super) fn near(&self, head: usize, config: BracketConfig<'_>) -> Option<BracketMatch> {
        directional_bracket_near_text(self.text, head, config.after_cursor, |at, dir| {
            self.directional(at, dir, config)
        })
    }

    fn directional(
        &self,
        pos: usize,
        direction: BracketDirection,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        if !self.text.is_char_boundary(pos) || self.text.splits_raw_crlf(pos) {
            return None;
        }
        let node = self.root.resolve_at(pos, Some(bracket_side(direction)));
        if let Some(hit) =
            match_marked_bracket(self.text, node, pos, direction, bracket_pairs(config))
        {
            return Some(hit);
        }
        // The plain scan can see both bytes of a raw CRLF ending. Neither
        // byte alone is a valid delimiter range.
        match_configured_editor_text(self.lines, pos, direction, config, |at| {
            !self.text.splits_raw_crlf(at)
                && !self.text.splits_raw_crlf(at + 1)
                && self.root.resolve_at(at, Some(Assoc::After)).kind() == node.kind()
        })
        .filter(|hit| {
            !self.text.splits_raw_crlf(hit.start.start) && !self.text.splits_raw_crlf(hit.start.end)
        })
    }
}

fn bracket_side(direction: BracketDirection) -> Assoc {
    if direction == Forward {
        Assoc::After
    } else {
        Assoc::Before
    }
}

fn match_marked_bracket(
    text: &Text,
    node: WastNode<'_>,
    pos: usize,
    direction: BracketDirection,
    pairs: &str,
) -> Option<BracketMatch> {
    std::iter::successors(Some(node), |node| node.parent()).find_map(|token| {
        let mates = matching_names(token, direction, pairs)?;
        if token.data().range.is_empty() {
            return None;
        }
        let start = bracket_handle(text, token).filter(|r| match direction {
            Forward => r.contains(&pos),
            Backward => r.start < pos && pos <= r.end,
        })?;
        Some(match_marked(text, token, start, mates, direction, pairs))
    })
}

fn bracket_handle(text: &Text, token: WastNode<'_>) -> Option<Range<usize>> {
    let handle = match token.prop(&BRACKET_MATCHING_HANDLE) {
        Some(Some(select)) => select(token)?,
        _ => token,
    };
    if !std::ptr::eq(handle.nodes, token.nodes)
        || !handle.coordinates.same_projection(token.coordinates)
    {
        return None;
    }
    let range = handle.range();
    valid_range(text, &range).then_some(range)
}

fn valid_range(text: &Text, range: &Range<usize>) -> bool {
    !range.is_empty()
        && text.is_valid_range(range.clone())
        && !text.splits_raw_crlf(range.start)
        && !text.splits_raw_crlf(range.end)
}

fn match_marked(
    text: &Text,
    token: WastNode<'_>,
    start: Range<usize>,
    mates: BracketMates<'_>,
    direction: BracketDirection,
    pairs: &str,
) -> BracketMatch {
    let mut hit = BracketMatch {
        start,
        end: None,
        matched: false,
    };
    let Some(parent) = token.parent() else {
        return hit;
    };
    let range = &token.data().range;
    let children = &parent.data().children;
    let forward = direction == Forward;
    let opposite = if forward { Backward } else { Forward };
    // Start at the equivalent of Lezer's childAfter/childBefore. The
    // boundary belongs to the marked token, not its highlight handle.
    let mut siblings = if forward {
        let first = children.partition_point(|&id| token.nodes[id].range.end <= range.end);
        children[first..].iter()
    } else {
        let end = children.partition_point(|&id| token.nodes[id].range.start < range.start);
        children[..end].iter()
    };
    let mut depth = 0;
    while let Some(&id) = if forward {
        siblings.next()
    } else {
        siblings.next_back()
    } {
        let sibling = WastNode { id, ..token };
        let other = &sibling.data().range;
        if (forward && other.start < range.end) || (!forward && other.end > range.start) {
            continue;
        }
        if depth == 0 && !other.is_empty() && mates.contains(sibling.node_type().name()) {
            hit.matched = true;
            hit.end = bracket_handle(text, sibling);
            break;
        }
        if matching_names(sibling, direction, pairs).is_some() {
            depth += 1;
        } else if matching_names(sibling, opposite, pairs).is_some() {
            if depth == 0 {
                hit.end = bracket_handle(text, sibling);
                break;
            }
            depth -= 1;
        }
    }
    hit
}

fn delimiter_index(kind: WastNodeKind) -> Option<usize> {
    match kind {
        WastNodeKind::OpenParen => Some(0),
        WastNodeKind::CloseParen => Some(1),
        _ => None,
    }
}

fn matching_names<'a>(
    node: WastNode<'a>,
    direction: BracketDirection,
    pairs: &'a str,
) -> Option<BracketMates<'a>> {
    node_delimiter(node.node_type(), direction, pairs)
}

pub(super) struct QuoteSyntax<'a> {
    pub(super) text: &'a Text,
    pub(super) root: WastNode<'a>,
    pub(super) origin: usize,
    pub(super) through: usize,
}

impl CloseBracketSyntax for QuoteSyntax<'_> {
    fn resolve(&self, pos: usize, side: Option<Assoc>) -> Option<usize> {
        let at = pos.checked_sub(self.origin)?;
        if at > self.through || !self.text.is_char_boundary(at) || self.text.splits_raw_crlf(at) {
            return None;
        }
        let node = self.root.resolve_at(at, side);
        (node.range().end <= self.through).then_some(node.id)
    }

    fn range(&self, node: usize) -> Range<usize> {
        let range = &self.root.nodes[node].range;
        self.origin + range.start..self.origin + range.end.min(self.through)
    }

    fn parent(&self, node: usize) -> Option<usize> {
        self.root.nodes[node].parent
    }

    fn first_child(&self, node: usize) -> Option<usize> {
        let child = *self.root.nodes[node].children.first()?;
        (self.root.nodes[child].range.end <= self.through).then_some(child)
    }
}
