use std::sync::Arc;

use super::{
    super::{
        brackets::{
            BracketConfig, BracketDirection,
            BracketDirection::{Backward, Forward},
            BracketMatch, bracket_pairs, directional_bracket_near_text, editor_bracket_index,
            match_configured_editor_text, match_editor_text, named_delimiter,
        },
        lezer::{BRACKET_MATCHING_HANDLE, CLOSED_BY, LrSyntaxNode, OPENED_BY, match_lr_marked},
    },
    Side, XmlDocument, XmlNode,
    XmlNodeKind::{self, *},
    stock_node_types,
};

impl XmlDocument {
    /// Match XML syntax at a collapsed caret with default editor settings.
    /// The caret and result ranges use UTF-8 bytes in the original text.
    /// Return `None` if the caret is invalid or splits a raw CRLF ending.
    pub fn bracket_near(&self, head: usize) -> Option<BracketMatch> {
        directional_bracket_near_text(self.text(), head, true, |pos, direction| {
            self.match_bracket(pos, direction, None)
        })
    }

    /// Match XML at a UTF-8 caret using explicit matching options. Tag names
    /// and punctuation use the grammar; only plain scans use the UTF-16 limit.
    pub fn bracket_near_with_config(
        &self,
        head: usize,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        directional_bracket_near_text(self.text(), head, config.after_cursor, |pos, dir| {
            self.match_bracket_at(pos, dir, config)
        })
    }

    /// Match in one direction at an original UTF-8 byte position. The
    /// `after_cursor` option applies only to caret queries. A position inside
    /// a raw CRLF ending has no match.
    pub fn match_bracket_at(
        &self,
        pos: usize,
        direction: BracketDirection,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        self.match_bracket(pos, direction, Some(config))
    }

    fn match_bracket(
        &self,
        pos: usize,
        direction: BracketDirection,
        config: Option<BracketConfig<'_>>,
    ) -> Option<BracketMatch> {
        let text = self.text();
        if !text.is_char_boundary(pos) || text.splits_raw_crlf(pos) {
            return None;
        }
        let forward = direction == Forward;
        let side = if forward { Side::Right } else { Side::Left };
        let node = self.path(pos, side).last()?;
        let pairs = config.map(bracket_pairs);
        let configured = self.has_configured_brackets();
        let marked = if configured {
            match_lr_marked(
                text,
                LrSyntaxNode::xml(node),
                pos,
                direction,
                pairs.unwrap_or("()[]{}"),
            )
        } else {
            Self::match_stock_marked(node, pos, direction, pairs)
        };
        if marked.is_some() {
            return marked;
        }

        let same_syntax = |at| {
            self.path(at, Side::Right).last().is_some_and(|candidate| {
                if configured && let (Some(a), Some(b)) = (candidate.node_type(), node.node_type())
                {
                    std::ptr::eq(a, b)
                } else {
                    candidate.kind() == node.kind()
                }
            })
        };
        if let Some(config) = config {
            return match_configured_editor_text(
                self.editor_lines(),
                pos,
                direction,
                config,
                |at| {
                    // Neither byte of a raw CRLF is a delimiter on its own.
                    !text.splits_raw_crlf(at) && !text.splits_raw_crlf(at + 1) && same_syntax(at)
                },
            )
            .filter(|hit| {
                !text.splits_raw_crlf(hit.start.start) && !text.splits_raw_crlf(hit.start.end)
            });
        }
        let at = if forward { pos } else { pos.checked_sub(1)? };
        let index = editor_bracket_index(*text.as_str().as_bytes().get(at)?)?;
        if index.is_multiple_of(2) != forward {
            return None;
        }
        match_editor_text(self.editor_lines(), at..at + 1, index, same_syntax)
    }

    fn has_configured_brackets(&self) -> bool {
        let stock = stock_node_types();
        !self.node_types.same_set(stock)
            && self
                .node_types
                .iter()
                .zip(stock.iter())
                .any(|(row, original)| {
                    row.prop(&CLOSED_BY) != original.prop(&CLOSED_BY)
                        || row.prop(&OPENED_BY) != original.prop(&OPENED_BY)
                        || match (
                            row.prop(&BRACKET_MATCHING_HANDLE).and_then(Option::as_ref),
                            original
                                .prop(&BRACKET_MATCHING_HANDLE)
                                .and_then(Option::as_ref),
                        ) {
                            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                            (None, None) => false,
                            _ => true,
                        }
                })
    }

    fn match_stock_marked(
        node: XmlNode<'_>,
        pos: usize,
        direction: BracketDirection,
        pairs: Option<&str>,
    ) -> Option<BracketMatch> {
        let forward = direction == Forward;
        for token in std::iter::successors(Some(node), |node| node.parent()) {
            let Some(mates) = matching(token.kind(), direction, pairs) else {
                continue;
            };
            if token.data().range.is_empty() {
                continue;
            }
            let Some(handle) = handle(token).filter(|node| {
                let range = &node.data().range;
                if forward {
                    range.start <= pos && pos < range.end
                } else {
                    range.start < pos && pos <= range.end
                }
            }) else {
                continue;
            };
            return Some(match_marked(token, handle, mates, direction, pairs));
        }

        None
    }
}

// The XML grammar uses lists of target kinds, not fixed pairs. In particular,
// `</` is a target for a backward scan from `>`, but cannot start a scan.
fn matching_kinds(kind: XmlNodeKind, forward: bool) -> &'static [XmlNodeKind] {
    match (forward, kind) {
        (true, OpenTag) => &[CloseTag, MissingCloseTag],
        (true, StartTag) => &[SelfCloseEndTag, EndTag],
        (false, CloseTag) => &[OpenTag],
        (false, EndTag) => &[StartTag, StartCloseTag],
        (false, SelfCloseEndTag) => &[StartTag],
        _ => &[],
    }
}

enum Mates<'a> {
    Grammar(&'static [XmlNodeKind]),
    Named(Option<&'a str>),
}

impl Mates<'_> {
    fn contains(&self, kind: XmlNodeKind) -> bool {
        match self {
            Self::Grammar(kinds) => kinds.contains(&kind),
            Self::Named(name) => *name == Some(kind.name()),
        }
    }
}

fn matching(
    kind: XmlNodeKind,
    direction: BracketDirection,
    pairs: Option<&str>,
) -> Option<Mates<'_>> {
    let kinds = matching_kinds(kind, direction == Forward);
    if !kinds.is_empty() {
        return Some(Mates::Grammar(kinds));
    }
    named_delimiter(kind.name(), direction, pairs?).map(Mates::Named)
}

fn handle(node: XmlNode<'_>) -> Option<XmlNode<'_>> {
    match node.kind() {
        OpenTag | CloseTag => node.bracket_matching_handle(),
        _ => Some(node),
    }
}

fn match_marked(
    token: XmlNode<'_>,
    start: XmlNode<'_>,
    mates: Mates<'_>,
    direction: BracketDirection,
    pairs: Option<&str>,
) -> BracketMatch {
    let forward = direction == Forward;
    let opposite = if forward { Backward } else { Forward };
    let mut hit = BracketMatch {
        start: start.range(),
        end: None,
        matched: false,
    };
    let Some(parent) = token.parent() else {
        return hit;
    };
    let range = &token.data().range;
    let children = &parent.data().children;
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
        let sibling = XmlNode { id, ..token };
        let other = &sibling.data().range;
        if (forward && other.start < range.end) || (!forward && other.end > range.start) {
            continue;
        }
        let kind = sibling.kind();
        if depth == 0 && mates.contains(kind) && !other.is_empty() {
            hit.end = handle(sibling).map(XmlNode::range);
            hit.matched = true;
            break;
        }
        if matching(kind, direction, pairs).is_some() {
            depth += 1;
        } else if matching(kind, opposite, pairs).is_some() {
            if depth == 0 {
                hit.end = handle(sibling)
                    .map(XmlNode::range)
                    .filter(|r| !r.is_empty());
                break;
            }
            depth -= 1;
        }
    }
    hit
}
