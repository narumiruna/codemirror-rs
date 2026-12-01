use std::ops::Range;

use super::{JavaDocument, JavaNode};
use crate::{
    Assoc, EditorState,
    autocomplete::brackets::CloseBracketSyntax,
    language::{
        brackets::{
            BracketConfig, BracketDirection, BracketDirection::Forward, BracketMatch,
            bracket_pairs, directional_bracket_near_text, editor_bracket_index,
            match_configured_editor_text, match_editor_siblings, match_editor_text,
            match_named_siblings, named_delimiter,
        },
        lezer::{CLOSED_BY, LrParseOutput, LrPublication, LrSyntaxNode, match_lr_marked},
        line_projection::splits_crlf,
        markdown::markdown_snapshot,
    },
    language_data::NativeSyntax,
};

impl JavaDocument {
    /// Match a delimiter or a bracket in a comment or literal near a caret.
    /// Positions and results use original UTF-8 bytes. Prefer the left bracket.
    pub fn bracket_near(&self, head: usize) -> Option<BracketMatch> {
        if !self.text().is_char_boundary(head) {
            return None;
        }
        let bytes = self.text().as_str().as_bytes();
        [head.checked_sub(1), Some(head)]
            .into_iter()
            .flatten()
            .find_map(|at| self.match_bracket(at, editor_bracket_index(*bytes.get(at)?)?))
    }

    /// Find a bracket near a UTF-8 caret with explicit matching options.
    /// Grammar delimiters use configured roles and handles on verified trees.
    /// The UTF-16 scan limit applies only to plain text fallback.
    pub fn bracket_near_with_config(
        &self,
        head: usize,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        directional_bracket_near_text(self.text(), head, config.after_cursor, |pos, dir| {
            self.match_bracket_at(pos, dir, config)
        })
    }

    /// Match from a UTF-8 byte position and direction. `after_cursor` only
    /// applies to caret queries. Reject positions inside raw CRLF endings.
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
        let pairs = bracket_pairs(config);
        let side = if direction == Forward {
            Assoc::After
        } else {
            Assoc::Before
        };
        let node = self.resolve(pos, Some(side));
        if self.grammar_tree {
            if let Some(hit) =
                match_lr_marked(text, LrSyntaxNode::java(node, self), pos, direction, pairs)
            {
                return Some(hit);
            }
        } else {
            for token in std::iter::successors(Some(node), |node| node.parent()) {
                if token.data().range.is_empty() {
                    continue;
                }
                let Some(expected) = matching_name(token, direction, pairs) else {
                    continue;
                };
                return Some(match_named_siblings(
                    token.range(),
                    direction,
                    expected,
                    token.parent().into_iter().flat_map(JavaNode::children),
                    |sibling| (sibling.range(), sibling.name()),
                    |sibling, dir| matching_name(sibling, dir, pairs).is_some(),
                ));
            }
        }
        match_configured_editor_text(self.syntax_lines(), pos, direction, config, |at| {
            !text.splits_raw_crlf(at)
                && !text.splits_raw_crlf(at + 1)
                && self.resolve(at, Some(Assoc::After)).term() == node.term()
        })
        .filter(|hit| {
            !text.splits_raw_crlf(hit.start.start) && !text.splits_raw_crlf(hit.start.end)
        })
    }

    pub(in crate::language) fn bracket_node(
        &self,
        at: usize,
        side: Assoc,
    ) -> Option<LrSyntaxNode<'_>> {
        (self.grammar_tree
            && self.text().is_char_boundary(at)
            && !splits_crlf(self.text().as_str(), at))
        .then(|| LrSyntaxNode::java(self.resolve(at, Some(side)), self))
    }

    fn match_bracket(&self, at: usize, index: usize) -> Option<BracketMatch> {
        let (position, side) = if index.is_multiple_of(2) {
            (at, Assoc::After)
        } else {
            (at + 1, Assoc::Before)
        };
        let node = self.resolve(position, Some(side));
        if delimiter(node) == Some(index) {
            let siblings = node
                .parent()?
                .children()
                .filter_map(|sibling| Some((sibling.range(), delimiter(sibling)?)));
            return Some(match_editor_siblings(node.range(), index, siblings));
        }
        match_editor_text(self.syntax_lines(), at..at + 1, index, |other| {
            self.resolve(other, Some(Assoc::After)).term() == node.term()
        })
    }

    pub(crate) fn bracket_gap_for_indent(&self, at: usize) -> Option<Range<usize>> {
        self.covered_bracket_gap(at, |_| true)
    }

    fn covered_bracket_gap(
        &self,
        at: usize,
        covers: impl Fn(usize) -> bool,
    ) -> Option<Range<usize>> {
        if !self.grammar_tree
            || !covers(at)
            || !self.text().is_char_boundary(at)
            || splits_crlf(self.text().as_str(), at)
        {
            return None;
        }
        let node = self.resolve(at, None);
        let before = node
            .children()
            .rev()
            .find(|child| child.range().start < at)?;
        let after = node.children().find(|child| child.range().end > at)?;
        let gap = before.range().end..after.range().start;
        let closes = self.node_type(before.term())?.prop(&CLOSED_BY)?;
        (gap.start <= at
            && at <= gap.end
            && covers(after.range().end)
            && closes.iter().any(|name| name == after.name()))
        .then_some(gap)
    }

    /// Adapt the parsed nodes to quote input in a host document. `origin`
    /// is the byte offset of the Java body in that document.
    pub fn quote_syntax_in(&self, origin: usize) -> impl CloseBracketSyntax + '_ {
        Quotes {
            doc: self,
            origin,
            output: None,
        }
    }
}

/// Find a delimiter gap from the current published Java viewport syntax.
/// A host must still verify same-line whitespace before editing the gap.
/// Staged trees and tokens beyond published coverage cannot supply a gap.
pub fn viewport_bracket_gap(state: &EditorState, at: usize) -> Option<Range<usize>> {
    let (doc, output) = LrPublication::java_document(state)?;
    doc.covered_bracket_gap(at, |end| output.covers(end, state.text().len()))
}

/// Find a delimiter gap in an installed Java fence in Markdown. The gap
/// must be in one source segment and uses parent byte coordinates.
pub fn mounted_bracket_gap(state: &EditorState, at: usize) -> Option<Range<usize>> {
    if !state.text().is_char_boundary(at) || splits_crlf(state.text().as_str(), at) {
        return None;
    }
    let snapshot = markdown_snapshot(state)?;
    snapshot.markdown_mounts().find_map(|mount| {
        let NativeSyntax::Java(doc) = mount.syntax() else {
            return None;
        };
        let map = mount.source_map();
        let (segment, local) = map
            .segment_at(at, Assoc::After)
            .or_else(|| map.segment_at(at, Assoc::Before))?;
        let gap = doc.bracket_gap_for_indent(local + (at - segment.start))?;
        if gap.start < local || gap.end - local > segment.len() {
            return None;
        }
        Some(segment.start + (gap.start - local)..segment.start + (gap.end - local))
    })
}

pub(crate) fn published_quote_syntax(
    state: &EditorState,
    use_syntax: &mut dyn FnMut(&dyn CloseBracketSyntax),
) -> bool {
    let Some((doc, output)) = LrPublication::java_document(state) else {
        return false;
    };
    use_syntax(&Quotes {
        doc,
        origin: 0,
        output: Some(output),
    });
    true
}

struct Quotes<'a> {
    doc: &'a JavaDocument,
    origin: usize,
    output: Option<&'a LrParseOutput>,
}

impl Quotes<'_> {
    fn covers(&self, at: usize) -> bool {
        self.output
            .is_none_or(|out| out.covers(at, self.doc.text().len()))
    }

    fn covers_node(&self, node: usize) -> bool {
        self.covers(self.doc.editor_nodes()[node].range.end)
    }
}

impl CloseBracketSyntax for Quotes<'_> {
    fn resolve(&self, pos: usize, side: Option<Assoc>) -> Option<usize> {
        let position = pos.checked_sub(self.origin)?;
        if !self.doc.text().is_char_boundary(position)
            || !self.covers(position)
            || (self.output.is_some() && splits_crlf(self.doc.text().as_str(), position))
        {
            return None;
        }
        let node = self.doc.resolve(position, side).id;
        self.covers_node(node).then_some(node)
    }

    fn range(&self, node: usize) -> Range<usize> {
        let mut range = self.doc.editor_nodes()[node].range.clone();
        if let Some(output) = self.output {
            range.end = range.end.min(output.parsed_to);
        }
        self.origin + range.start..self.origin + range.end
    }

    fn parent(&self, node: usize) -> Option<usize> {
        self.doc.editor_nodes()[node].parent
    }

    fn first_child(&self, node: usize) -> Option<usize> {
        self.doc.editor_nodes()[node]
            .children
            .first()
            .copied()
            .filter(|&node| self.covers_node(node))
    }
}

fn matching_name<'a>(
    node: JavaNode<'_>,
    direction: BracketDirection,
    pairs: &'a str,
) -> Option<Option<&'a str>> {
    let expected = if direction == Forward {
        node.closed_by()
    } else {
        node.opened_by()
    };
    // Only parentheses and braces have props. Array bracket nodes use names.
    expected.map_or_else(
        || named_delimiter(node.name(), direction, pairs),
        |name| Some(Some(name)),
    )
}

fn delimiter(node: JavaNode<'_>) -> Option<usize> {
    let &[byte] = node.name().as_bytes() else {
        return None;
    };
    editor_bracket_index(byte)
}
