use std::ops::Range;

use crate::{
    Assoc, EditorState,
    autocomplete::brackets::CloseBracketSyntax,
    language::{
        brackets::{
            BracketConfig, BracketDirection, BracketDirection::Forward, BracketMatch,
            bracket_pairs, directional_bracket_near_text, match_configured_editor_text,
        },
        lezer::{LrParseOutput, LrPublication, LrSyntaxNode, match_lr_marked},
        line_projection::splits_crlf,
    },
};

use super::CppDocument;

impl CppDocument {
    /// Match C or C++ delimiters near a UTF-8 caret. Marked delimiters use
    /// configured roles and handles on syntax siblings. Plain scans compare
    /// exact grammar terms and measure distance in logical UTF-16 chunks.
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
        let side = if direction == Forward {
            Assoc::After
        } else {
            Assoc::Before
        };
        let node = self.path(pos, Some(side)).last()?;
        if let Some(hit) = match_lr_marked(
            text,
            LrSyntaxNode::cpp(node),
            pos,
            direction,
            bracket_pairs(config),
        ) {
            return Some(hit);
        }
        let term = node.data().term;
        match_configured_editor_text(self.syntax_lines(), pos, direction, config, |at| {
            !text.splits_raw_crlf(at)
                && !text.splits_raw_crlf(at + 1)
                && self
                    .path(at, Some(Assoc::After))
                    .last()
                    .is_some_and(|candidate| candidate.data().term == term)
        })
        .filter(|hit| {
            !text.splits_raw_crlf(hit.start.start) && !text.splits_raw_crlf(hit.start.end)
        })
    }

    /// Adapt the tree to quote input at the host byte offset `origin`.
    pub fn quote_syntax_in(&self, origin: usize) -> impl CloseBracketSyntax + '_ {
        Quotes {
            doc: self,
            origin,
            output: None,
        }
    }
}

pub(crate) fn published_quote_syntax(
    state: &EditorState,
    visit: &mut dyn FnMut(&dyn CloseBracketSyntax),
) -> bool {
    let Some((doc, output)) = LrPublication::cpp_document(state) else {
        return false;
    };
    visit(&Quotes {
        doc,
        origin: 0,
        output: Some(output),
    });
    true
}

struct Quotes<'a> {
    doc: &'a CppDocument,
    origin: usize,
    output: Option<&'a LrParseOutput>,
}

impl Quotes<'_> {
    fn covers(&self, at: usize) -> bool {
        self.output
            .is_none_or(|output| output.covers(at, self.doc.text().len()))
    }
}

impl CloseBracketSyntax for Quotes<'_> {
    fn resolve(&self, pos: usize, side: Option<Assoc>) -> Option<usize> {
        let at = pos.checked_sub(self.origin)?;
        if !self.doc.text().is_char_boundary(at)
            || !self.covers(at)
            || (self.output.is_some() && splits_crlf(self.doc.text().as_str(), at))
        {
            return None;
        }
        let node = self.doc.path(at, side).last()?;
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
