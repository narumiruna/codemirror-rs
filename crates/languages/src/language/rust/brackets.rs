use std::ops::Range;

use super::{RustDocument, RustNodeKind};
use crate::{
    Assoc, EditorState,
    autocomplete::brackets::CloseBracketSyntax,
    language::{
        brackets::{
            BracketConfig, BracketDirection, BracketDirection::Forward, BracketMatch,
            bracket_pairs, directional_bracket_near_text, editor_bracket_index,
            match_configured_editor_text, match_editor_siblings, match_editor_text,
        },
        lezer::{LrParseOutput, LrPublication, LrSyntaxNode, match_lr_marked},
        line_projection::splits_crlf,
    },
};

impl RustDocument {
    /// Match a bracket next to `head`, preferring the character on the left.
    /// Structural delimiters match siblings. Brackets in comments or literals
    /// can only pair with characters of the same syntax type. All offsets use
    /// original UTF-8 bytes.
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
    /// Marked delimiters use the configured rows. Only plain scans use the UTF-16 limit.
    pub fn bracket_near_with_config(
        &self,
        head: usize,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        directional_bracket_near_text(self.text(), head, config.after_cursor, |pos, dir| {
            self.match_bracket_at(pos, dir, config)
        })
    }

    /// Match from an original UTF-8 byte position in the specified direction.
    /// `after_cursor` applies only to caret queries. Positions inside a raw CRLF ending return `None`.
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
            LrSyntaxNode::rust(node),
            pos,
            direction,
            bracket_pairs(config),
        ) {
            return Some(hit);
        }
        // Several grammar terms can share one visible node name.
        let term = node.data().term;
        let kind = node.kind();
        let same_fallback_kind = term.is_none() && fallback_kind_can_pair(kind);
        match_configured_editor_text(self.syntax_lines(), pos, direction, config, |at| {
            !text.splits_raw_crlf(at)
                && !text.splits_raw_crlf(at + 1)
                && self
                    .path(at, Some(Assoc::After))
                    .last()
                    .is_some_and(|candidate| match term {
                        Some(_) => candidate.data().term == term,
                        None => {
                            candidate.id == node.id
                                || (same_fallback_kind && candidate.kind() == kind)
                        }
                    })
        })
        .filter(|hit| {
            !text.splits_raw_crlf(hit.start.start) && !text.splits_raw_crlf(hit.start.end)
        })
    }

    fn match_bracket(&self, at: usize, index: usize) -> Option<BracketMatch> {
        let (position, side) = if index.is_multiple_of(2) {
            (at, Assoc::After)
        } else {
            (at + 1, Assoc::Before)
        };
        let node = self.path(position, Some(side)).last()?;
        if delimiter(node.kind()) == Some(index) {
            let siblings = node
                .parent()?
                .children()
                .filter_map(|sibling| Some((sibling.range(), delimiter(sibling.kind())?)));
            return Some(match_editor_siblings(node.range(), index, siblings));
        }
        match_editor_text(self.syntax_lines(), at..at + 1, index, |other| {
            self.path(other, Some(Assoc::After))
                .last()
                .is_some_and(|candidate| candidate.kind() == node.kind())
        })
    }

    /// Adapt native Rust nodes to quote input in a host document. `origin`
    /// is the byte offset of the Rust body in the host.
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
    let Some((doc, output)) = LrPublication::rust_document(state) else {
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
    doc: &'a RustDocument,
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

fn fallback_kind_can_pair(kind: RustNodeKind) -> bool {
    use RustNodeKind::*;
    // Without a grammar term, keep the conservative kind check.
    !matches!(
        kind,
        Identifier
            | ScopedIdentifier
            | ScopedTypeIdentifier
            | ArithOp
            | LetDeclaration
            | BitOp
            | LogicOp
            | MatchArm
            | MacroInvocation
            | ParamList
            | Parameter
            | DeclarationList
            | AttributeItem
            | FunctionItem
            | VariadicParameter
            | StaticItem
            | ExpressionStatement
    )
}

fn delimiter(kind: RustNodeKind) -> Option<usize> {
    let &[byte] = kind.name().as_bytes() else {
        return None;
    };
    editor_bracket_index(byte)
}
