use std::ops::Range;

use crate::{
    Assoc, EditorState, autocomplete::brackets::CloseBracketSyntax,
    language::line_projection::splits_crlf,
};

use super::{
    super::{
        brackets::{
            BracketConfig, BracketDirection, BracketDirection::Forward, BracketMatch,
            bracket_pairs, directional_bracket_near_text, editor_bracket_index,
            match_configured_editor_text, match_editor_siblings, match_editor_text,
        },
        lezer::{CLOSED_BY, LrParseOutput, LrPublication, LrSyntaxNode, match_lr_marked},
    },
    EditorLinePolicy, LezerDocument, LezerNode, LezerNodeKind,
};

impl LezerNodeKind {
    // The pinned grammar's `closedBy` and `openedBy` properties. Only the
    // punctuation nodes carry them, not the characters inside other tokens.
    pub(super) const fn closed_by(self) -> Option<Self> {
        match self {
            Self::OpenParen => Some(Self::CloseParen),
            Self::OpenBracket => Some(Self::CloseBracket),
            Self::OpenBrace => Some(Self::CloseBrace),
            _ => None,
        }
    }

    const fn opened_by(self) -> Option<Self> {
        match self {
            Self::CloseParen => Some(Self::OpenParen),
            Self::CloseBracket => Some(Self::OpenBracket),
            Self::CloseBrace => Some(Self::OpenBrace),
            _ => None,
        }
    }

    fn matching(self, forward: bool) -> Option<Self> {
        if forward {
            self.closed_by()
        } else {
            self.opened_by()
        }
    }

    fn delimiter_index(self) -> Option<usize> {
        if self.closed_by().is_some() || self.opened_by().is_some() {
            editor_bracket_index(self.name().as_bytes()[0])
        } else {
            None
        }
    }
}

impl LezerDocument {
    fn bracket_scan_lines(&self) -> &crate::Text {
        self.bracket_lines
            .get_or_init(|| {
                if self.line_policy != EditorLinePolicy::ExplicitLf
                    || self.text.has_explicit_lines()
                {
                    return None;
                }
                let text = self.text.as_str();
                // A CR before an explicit LF is part of the preceding scan chunk.
                // Keep source bytes and do not use this view for caret geometry.
                text.contains("\r\n")
                    .then(|| crate::Text::from_lines(&text.split('\n').collect::<Vec<_>>()))
            })
            .as_ref()
            .unwrap_or_else(|| self.syntax_lines())
    }

    /// Find the bracket next to this UTF-8 caret, preferring the bracket on
    /// its left. Marked delimiters match syntax siblings; other bracket
    /// characters can match only within the same syntax type.
    pub fn bracket_near(&self, head: usize) -> Option<BracketMatch> {
        if !self.text.is_char_boundary(head) {
            return None;
        }
        let source = self.text.as_str().as_bytes();
        [head.checked_sub(1), Some(head)]
            .into_iter()
            .flatten()
            .find_map(|at| self.match_bracket(at, editor_bracket_index(*source.get(at)?)?))
    }

    /// Find a bracket near a UTF-8 caret with explicit matching options.
    /// Marked delimiters use the grammar; only plain scans use the UTF-16 limit.
    /// A CR before an explicit LF counts as content in the scan.
    pub fn bracket_near_with_config(
        &self,
        head: usize,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        directional_bracket_near_text(self.text(), head, config.after_cursor, |pos, dir| {
            self.match_bracket_at(pos, dir, config)
        })
    }

    /// Match from this UTF-8 byte position and direction. `after_cursor`
    /// applies only to caret queries. Positions inside a raw CRLF ending return `None`.
    pub fn match_bracket_at(
        &self,
        pos: usize,
        direction: BracketDirection,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        let text = self.text();
        if !text.is_char_boundary(pos) || text.splits_raw_crlf(pos) {
            return None;
        }
        let side = if direction == Forward {
            Assoc::After
        } else {
            Assoc::Before
        };
        let node = self.resolve_at(pos, Some(side));
        if let Some(hit) = match_lr_marked(
            text,
            LrSyntaxNode::lezer(node),
            pos,
            direction,
            bracket_pairs(config),
        ) {
            return Some(hit);
        }
        let token = node.data();
        match_configured_editor_text(self.bracket_scan_lines(), pos, direction, config, |at| {
            let candidate = self.resolve_at(at, Some(Assoc::After)).data();
            !text.splits_raw_crlf(at)
                && !text.splits_raw_crlf(at + 1)
                && candidate.term == token.term
                && candidate.kind == token.kind
        })
        .filter(|hit| {
            !text.splits_raw_crlf(hit.start.start) && !text.splits_raw_crlf(hit.start.end)
        })
    }

    /// Find the gap between adjacent grammar delimiters at a byte offset.
    /// Use the configured delimiter pairs when the opener has a verified row.
    /// The newline command checks line boundaries and whitespace.
    pub fn bracket_gap_for_indent(&self, position: usize) -> Option<Range<usize>> {
        self.covered_bracket_gap(position, |_| true)
    }

    fn covered_bracket_gap(
        &self,
        position: usize,
        covers: impl Fn(usize) -> bool,
    ) -> Option<Range<usize>> {
        if !self.text.is_char_boundary(position)
            || splits_crlf(self.text.as_str(), position)
            || !covers(position)
        {
            return None;
        }
        let node = self.resolve_at(position, None);
        let open = node
            .children()
            .rev()
            .find(|child| child.range().start < position)?;
        let close = node.children().find(|child| child.range().end > position)?;
        let gap = open.range().end..close.range().start;
        if gap.start > position || position > gap.end || !covers(close.range().end) {
            return None;
        }
        let matched = match open.node_type() {
            Some(row) => row
                .prop(&CLOSED_BY)?
                .iter()
                .any(|name| name == close.kind().name()),
            // Local recovery keeps delimiter names but does not have verified terms.
            None => open.kind().closed_by() == Some(close.kind()),
        };
        matched.then_some(gap)
    }

    /// Adapt this tree to quote input in a host document. `origin` is the
    /// byte offset of the grammar body in that document.
    pub fn quote_syntax_in(&self, origin: usize) -> impl CloseBracketSyntax + '_ {
        QuoteSyntax {
            doc: self,
            origin,
            output: None,
        }
    }

    pub(in crate::language) fn resolve_at(&self, at: usize, side: Option<Assoc>) -> LezerNode<'_> {
        let mut node = self.root();
        loop {
            let children = &node.data().children;
            let i = children.partition_point(|&id| {
                let end = self.nodes[id].range.end;
                end < at || (end == at && side != Some(Assoc::Before))
            });
            let Some(&id) = children.get(i) else {
                return node;
            };
            let start = self.nodes[id].range.start;
            if start > at || (start == at && side != Some(Assoc::After)) {
                return node;
            }
            node.id = id;
        }
    }

    fn match_bracket(&self, at: usize, index: usize) -> Option<BracketMatch> {
        let forward = index.is_multiple_of(2);
        let (pos, side) = if forward {
            (at, Assoc::After)
        } else {
            (at + 1, Assoc::Before)
        };
        let node = self.resolve_at(pos, Some(side));
        for ancestor in std::iter::successors(Some(node), |node| node.parent()) {
            if ancestor.kind().matching(forward).is_some() {
                let siblings = ancestor
                    .parent()
                    .into_iter()
                    .flat_map(LezerNode::children)
                    .filter_map(|sibling| {
                        Some((sibling.range(), sibling.kind().delimiter_index()?))
                    });
                return Some(match_editor_siblings(ancestor.range(), index, siblings));
            }
        }
        let token = node.data();
        match_editor_text(self.bracket_scan_lines(), at..at + 1, index, |at| {
            let candidate = self.resolve_at(at, Some(Assoc::After)).data();
            candidate.term == token.term && candidate.kind == token.kind
        })
    }
}

impl CloseBracketSyntax for LezerDocument {
    fn resolve(&self, pos: usize, side: Option<Assoc>) -> Option<usize> {
        self.quote_syntax_in(0).resolve(pos, side)
    }

    fn range(&self, node: usize) -> Range<usize> {
        self.quote_syntax_in(0).range(node)
    }

    fn parent(&self, node: usize) -> Option<usize> {
        self.quote_syntax_in(0).parent(node)
    }

    fn first_child(&self, node: usize) -> Option<usize> {
        self.quote_syntax_in(0).first_child(node)
    }
}

/// Return a delimiter gap for Enter from the published Lezer viewport tree.
/// The caller checks same-line whitespace. The caret and closer must be covered.
pub fn viewport_bracket_gap(state: &EditorState, position: usize) -> Option<Range<usize>> {
    let (doc, output) = LrPublication::lezer_document(state)?;
    doc.covered_bracket_gap(position, |at| output.covers(at, state.text().len()))
}

pub(crate) fn published_quote_syntax(
    state: &EditorState,
    visit: &mut dyn FnMut(&dyn CloseBracketSyntax),
) -> bool {
    let Some((doc, output)) = LrPublication::lezer_document(state) else {
        return false;
    };
    visit(&QuoteSyntax {
        doc,
        origin: 0,
        output: Some(output),
    });
    true
}

struct QuoteSyntax<'a> {
    doc: &'a LezerDocument,
    origin: usize,
    output: Option<&'a LrParseOutput>,
}

impl QuoteSyntax<'_> {
    fn covers(&self, at: usize) -> bool {
        self.output
            .is_none_or(|output| output.covers(at, self.doc.text().len()))
    }
}

impl CloseBracketSyntax for QuoteSyntax<'_> {
    fn resolve(&self, pos: usize, side: Option<Assoc>) -> Option<usize> {
        let at = pos.checked_sub(self.origin)?;
        if !self.doc.text.is_char_boundary(at)
            || !self.covers(at)
            || (self.output.is_some() && splits_crlf(self.doc.text.as_str(), at))
        {
            return None;
        }
        let node = self.doc.resolve_at(at, side);
        self.covers(node.range().end).then_some(node.id)
    }

    fn range(&self, node: usize) -> Range<usize> {
        let range = &self.doc.nodes[node].range;
        let end = self
            .output
            .map_or(range.end, |output| range.end.min(output.parsed_to));
        self.origin + range.start..self.origin + end
    }

    fn parent(&self, node: usize) -> Option<usize> {
        self.doc.nodes[node].parent
    }

    fn first_child(&self, node: usize) -> Option<usize> {
        self.doc.nodes[node]
            .children
            .first()
            .copied()
            .filter(|&child| self.covers(self.doc.nodes[child].range.end))
    }
}
