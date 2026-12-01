use std::{
    fmt,
    ops::Range,
    sync::{Arc, OnceLock},
};

use crate::{
    Assoc, EditorState, StateContext, StatePublication, Text,
    autocomplete::brackets::CloseBracketSyntax,
    language::{
        HighlightContext, HighlightSpan, IndentContext, LanguageData,
        bidi::IsolateRanges,
        brackets::{BracketConfig, BracketMatch},
        lezer::more_than_fifty_units,
        line_projection::{editor_lines, splits_crlf},
    },
    language_data::active_wast_viewport,
};

use super::data::WastNodeData;
use super::{
    ConfiguredHighlights, FOLD, WastDataNodes, WastNode, WastNodeKind, WastParseOutput,
    WastSyntaxTreeExt,
    brackets::{BracketSyntax, QuoteSyntax},
    indent::indentation_from_root,
    isolation,
};

/// Shared by states that hold the same parse result and line policy.
#[doc(hidden)]
pub struct WastPublication {
    pub(crate) output: Arc<WastParseOutput>,
    highlights: OnceLock<ConfiguredHighlights>,
    data_nodes: OnceLock<WastDataNodes>,
    indent_lines: OnceLock<Option<Text>>,
    isolates: OnceLock<IsolateRanges>,
}

impl fmt::Debug for WastPublication {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WastPublication")
            .field("parsed_to", &self.output.parsed_to)
            .field("complete", &self.output.complete)
            .finish_non_exhaustive()
    }
}

impl WastPublication {
    pub(crate) fn new(output: Arc<WastParseOutput>) -> Self {
        Self {
            output,
            highlights: OnceLock::new(),
            data_nodes: OnceLock::new(),
            indent_lines: OnceLock::new(),
            isolates: OnceLock::new(),
        }
    }

    pub(in crate::language) fn syntax_lines(state: &EditorState) -> Option<(&Self, &Text)> {
        let publication = state.publication::<Self>()?;
        let config = active_wast_viewport(&state.context())?;
        let text = state.text();
        let lines = publication.indent_lines.get_or_init(|| {
            config
                .lone_cr_breaks()
                .then(|| editor_lines(text.as_str()))
                .flatten()
        });
        Some((publication, lines.as_ref().unwrap_or(text)))
    }

    pub(in crate::language) fn indentation(
        &self,
        state: &EditorState,
        context: &IndentContext<'_>,
    ) -> Option<usize> {
        indentation_from_root(self.nodes().root(), Some(state), context, Some(0))
    }

    pub(in crate::language) fn foldable(
        &self,
        state: &EditorState,
        line: Range<usize>,
    ) -> Option<Range<usize>> {
        let text = state.text();
        let covers = |at| self.output.covers(at, text.len());
        if !text.is_valid_range(line.clone())
            || !covers(line.end)
            || splits_crlf(text.as_str(), line.start)
            || splits_crlf(text.as_str(), line.end)
        {
            return None;
        }
        let root = self.nodes().root();
        root.foldable_by(line.start, line.end, |node| {
            let end = node.range().end;
            if !self.output.complete
                && node.children().next_back().is_some_and(|child| {
                    child.kind() == WastNodeKind::Error && child.range().end == end
                })
                && !text
                    .slice(end..root.range().end)
                    .is_some_and(more_than_fifty_units)
            {
                return None;
            }
            let range = node.prop(&FOLD)?.as_ref()?(node, state)?;
            (text.is_valid_range(range.clone())
                && covers(range.end)
                && !splits_crlf(text.as_str(), range.start)
                && !splits_crlf(text.as_str(), range.end))
            .then_some(range)
        })
    }

    pub(in crate::language) fn bracket_near(
        &self,
        text: &Text,
        lines: &Text,
        head: usize,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        let covers = |at| self.output.covers(at, text.len());
        BracketSyntax {
            text,
            lines,
            root: self.nodes().root(),
        }
        .near(head, config)
        .filter(|hit| covers(hit.start.end) && hit.end.as_ref().is_none_or(|end| covers(end.end)))
    }

    pub(crate) fn quote_syntax(
        state: &EditorState,
        visit: &mut dyn FnMut(&dyn CloseBracketSyntax),
    ) -> bool {
        let Some(publication) = state.publication::<Self>() else {
            return false;
        };
        visit(&QuoteSyntax {
            text: state.text(),
            root: publication.nodes().root(),
            origin: 0,
            through: publication.output.parsed_to,
        });
        true
    }

    pub(super) fn root(&self) -> WastNode<'_> {
        self.nodes().root()
    }

    pub(super) fn isolate_ranges(&self) -> &IsolateRanges {
        self.isolates.get_or_init(|| {
            let root = self.root();
            isolation::index(root.nodes, root.node_types, self.output.parsed_to)
        })
    }

    fn nodes(&self) -> &WastDataNodes {
        self.data_nodes
            .get_or_init(|| WastDataNodes::new(&self.output.tree))
    }

    #[cfg(test)]
    pub(crate) fn has_data_nodes(&self) -> bool {
        self.data_nodes.get().is_some()
    }

    pub(crate) fn highlights(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = HighlightSpan<'_>> {
        self.highlights
            .get_or_init(|| ConfiguredHighlights::build(self.output.tree.root()))
            .clipped(range)
    }
}

impl WastParseOutput {
    pub(crate) fn covers(&self, upto: usize, len: usize) -> bool {
        self.parsed_to >= upto && (upto < len || self.complete)
    }
}

impl StatePublication for WastPublication {
    fn retain(&self, start: &StateContext<'_>, next: &StateContext<'_>) -> bool {
        active_wast_viewport(start).is_some_and(|old| {
            active_wast_viewport(next).is_some_and(|new| Arc::ptr_eq(&old, &new))
        })
    }
}

/// Queries for the WAST viewport publication on an editor state.
pub trait WastStateExt {
    /// Read the published tree at a covered UTF-8 byte offset.
    fn wast_syntax_tree(&self, upto: usize) -> Option<Arc<WastParseOutput>>;

    /// Get the highlight context for a nonempty published byte range.
    fn wast_viewport_highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext>;

    #[doc(hidden)]
    fn wast_publication_for_range(&self, range: &Range<usize>) -> Option<&WastPublication>;

    #[doc(hidden)]
    fn wast_viewport_data(&self, position: usize, side: Assoc) -> Vec<Arc<LanguageData>>;
}

impl WastStateExt for EditorState {
    /// Read the published WAST viewport tree at a raw UTF-8 byte boundary.
    /// EOF requires a complete parse. A token can extend past the reported
    /// coverage. This does not read staged output or synchronous attachments.
    fn wast_syntax_tree(&self, upto: usize) -> Option<Arc<WastParseOutput>> {
        let output = &self.publication::<WastPublication>()?.output;
        (self.text().is_char_boundary(upto) && output.covers(upto, self.text().len()))
            .then(|| Arc::clone(output))
    }

    /// Read the root context for a nonempty raw UTF-8 byte range in the
    /// published viewport tree. Staged trees and token overrun do not extend
    /// coverage. This does not use the configured parser as a fallback.
    fn wast_viewport_highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext> {
        if range.is_empty() {
            return None;
        }
        self.wast_publication_for_range(range)?
            .output
            .tree
            .wast_highlight_context()
    }

    fn wast_publication_for_range(&self, range: &Range<usize>) -> Option<&WastPublication> {
        let published = self.publication::<WastPublication>()?;
        (self.text().is_valid_range(range.clone())
            && published.output.covers(range.end, self.text().len()))
        .then_some(published)
    }

    fn wast_viewport_data(&self, position: usize, side: Assoc) -> Vec<Arc<LanguageData>> {
        let text = self.text();
        if !text.is_char_boundary(position)
            || (position > 0
                && position < text.len()
                && text.range_eq(position - 1..position + 1, "\r\n"))
        {
            return Vec::new();
        }
        let Some(config) = active_wast_viewport(&self.context()) else {
            return Vec::new();
        };
        config.root_node_type().configured_data_at(self, || {
            let published = self.publication::<WastPublication>()?;
            Some(published.nodes().resolve_at(position, side))
        })
    }
}
