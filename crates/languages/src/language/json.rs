//! Native JSON language services based on `@codemirror/lang-json` 6.0.2 and
//! `@lezer/json` 1.0.3. See `docs/licenses/codemirror-lang-json.txt`.
//!
//! Native editor syntax uses original UTF-8 byte ranges. The syntax tree uses
//! strict Lezer parsing first, then bounded Lezer recovery. If recovery cannot
//! finish within its limits, the local parser supplies the tree. The JSON parse
//! linter validates the input separately from the syntax tree.

use super::lezer::FoldRowComparison;
use std::{
    borrow::Cow,
    ops::Range,
    sync::{Arc, LazyLock, OnceLock},
};

use crate::{
    Assoc, ChangeSet, EditError, EditorState, RangeSet, Text,
    autocomplete::brackets::{CloseBracketConfig, CloseBracketSyntax},
    language_data::CloseBracketData,
    lint::Diagnostic,
    view::{MarkDecoration, Viewport},
};

use super::{
    BidiIsolateOptions, HighlightSpan, HighlightTag, IndentContext, IndentOptions, LanguageData,
    StreamSettings,
    bidi::IsolateRanges,
    fold::fold_on_line,
    lezer::{
        ConfiguredHighlights, ISOLATE, Isolation, NodeType, NodeTypes, NormalizedEdges, ParseError,
        ReuseStats, StyleTags, StyledNode, SyntaxTree, TreeFragment, select_tags,
    },
    lezer::{indent, service_node::LrSyntaxNode},
    line_projection::{NormalizedInput, NormalizedOffsets, editor_lines},
};

mod brackets;
mod editor_services;
mod job;
mod lexer;
mod linter;
mod lr;
mod parser;
#[cfg(test)]
mod structural_tests;
mod unit_lint;
mod unit_syntax;

pub(crate) use brackets::published_quote_syntax;
pub use brackets::{mounted_bracket_gap, viewport_bracket_gap};
pub use editor_services::{select_json_parent_syntax, viewport_bidi_isolate_marks};
pub use job::{JsonParseJob, JsonParseOutput, JsonParseStep, JsonUnitParseJob};
pub use lr::{parse_raw, parse_raw_ranges, parse_raw_utf16, parse_raw_utf16_ranges};
pub(crate) use lr::{parse_unit_fragments, stock_data_facet, stock_node_types};
pub use unit_lint::{
    json_lint_publication_utf16, json_parse_lint_source_utf16, json_pinned_state_linter,
};
pub(super) use unit_syntax::unit_syntax_field;
pub use unit_syntax::{
    JsonUnitBracketHandle, JsonUnitClockScheduler, JsonUnitFold, JsonUnitIdleClock,
    JsonUnitIdleStep, JsonUnitIdleWork, JsonUnitIndent, JsonUnitIndentContext, JsonUnitNode,
    JsonUnitScheduler, JsonUnitSyntax, JsonUnitViewport, JsonUnitViewportError,
    UNIT_BRACKET_MATCHING_HANDLE, UNIT_FOLD, UNIT_INDENT, json_syntax_utf16,
    select_json_parent_syntax_utf16,
};
pub(crate) use unit_syntax::{JsonUnitMode, install_json_utf16};

/// Install the stock lossless JSON language and its parse worker. Installation
/// and document edits use a 20 ms deadline. Lint is a separate extension.
pub fn json_extension_utf16() -> crate::utf16::Extension {
    crate::language_data::json_language()
        .budget_extension_utf16(crate::language::lezer::timed::stock_budget())
}

/// Brackets the upstream language asks the editor to close automatically.
pub const CLOSE_BRACKETS: [char; 3] = ['[', '{', '"'];

pub fn language_data() -> LanguageData {
    LanguageData::default()
        .with("closeBrackets", CLOSE_BRACKETS)
        .with("indentOnInput", indent_on_input as fn(&str) -> bool)
}

pub(crate) fn editor_language_data() -> LanguageData {
    language_data().with(
        "closeBrackets",
        CloseBracketData {
            brackets: Some(close_bracket_config().brackets),
            ..Default::default()
        },
    )
}

pub fn close_bracket_config() -> CloseBracketConfig<'static> {
    CloseBracketConfig {
        brackets: &["[", "{", "\""],
        ..CloseBracketConfig::default()
    }
}

/// Whether the text from a line's start to the cursor triggers reindentation.
pub fn indent_on_input(line_prefix: &str) -> bool {
    matches!(trim_js_space(line_prefix), "}" | "]")
}

/// The visible node types in the JSON grammar, including punctuation and errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JsonNodeKind {
    JsonText,
    Object,
    Array,
    Property,
    PropertyName,
    String,
    Number,
    True,
    False,
    Null,
    OpenBrace,
    CloseBrace,
    OpenBracket,
    CloseBracket,
    Colon,
    Comma,
    Error,
}

impl JsonNodeKind {
    /// The node's name in the upstream syntax tree.
    pub const fn name(self) -> &'static str {
        use JsonNodeKind::*;
        match self {
            JsonText => "JsonText",
            Object => "Object",
            Array => "Array",
            Property => "Property",
            PropertyName => "PropertyName",
            String => "String",
            Number => "Number",
            True => "True",
            False => "False",
            Null => "Null",
            OpenBrace => "{",
            CloseBrace => "}",
            OpenBracket => "[",
            CloseBracket => "]",
            Colon => ":",
            Comma => ",",
            Error => "⚠",
        }
    }

    /// Whether the pinned grammar specifies automatic bidirectional text isolation.
    pub const fn isolates_direction(self) -> bool {
        matches!(self, Self::PropertyName | Self::String)
    }

    fn highlight(self) -> Option<&'static [HighlightTag]> {
        static TAGS: LazyLock<[HighlightTag; 8]> = LazyLock::new(|| {
            [
                "string",
                "propertyName",
                "number",
                "bool",
                "null",
                "separator",
                "squareBracket",
                "brace",
            ]
            .map(HighlightTag::new)
        });
        use JsonNodeKind::*;
        let index = match self {
            String => 0,
            PropertyName => 1,
            Number => 2,
            True | False => 3,
            Null => 4,
            Colon | Comma => 5,
            OpenBracket | CloseBracket => 6,
            OpenBrace | CloseBrace => 7,
            _ => return None,
        };
        Some(std::slice::from_ref(&TAGS[index]))
    }
}

#[derive(Debug)]
struct Node {
    kind: JsonNodeKind,
    range: Range<usize>,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// A borrowed syntax node. An empty error range can mark missing syntax. A
/// nonempty error may have a child for a recognized but unexpected token.
#[derive(Clone, Copy)]
pub struct JsonNode<'a> {
    document: &'a JsonDocument,
    id: usize,
}

impl<'a> JsonNode<'a> {
    fn data(self) -> &'a Node {
        &self.document.nodes[self.id]
    }

    pub(super) fn same_tree(self, other: Self) -> bool {
        std::ptr::eq(self.document, other.document)
    }

    pub fn kind(self) -> JsonNodeKind {
        self.data().kind
    }

    /// Return the configured row for this JSON grammar term.
    pub fn node_type(self) -> &'a NodeType {
        self.document
            .node_types()
            .get(lr::term(self.kind()))
            .expect("JSON node has a term")
    }

    /// Select the rule for this node and its actual ancestors. This does not
    /// include inherited tags; use the document's spans for those.
    pub fn style_tags(self) -> Option<StyleTags<'a>> {
        let ancestors = std::iter::successors(self.parent(), |node| node.parent())
            .map(|node| node.kind().name());
        select_tags(self.node_type(), ancestors)
    }

    pub fn range(self) -> Range<usize> {
        self.data().range.clone()
    }

    pub fn parent(self) -> Option<Self> {
        self.data().parent.map(|id| Self { id, ..self })
    }

    /// Direct children in source order. Whitespace is not included.
    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.data()
            .children
            .iter()
            .map(move |&id| Self { id, ..self })
    }

    /// Range inside the first and last children of an object or array.
    /// For an unfinished container with a final error, fold to the node's end.
    pub fn fold_range(self) -> Option<Range<usize>> {
        fold_bounds(&self.document.nodes, self.id)
    }
}

impl<'a> StyledNode<'a> for JsonNode<'a> {
    fn child(self, index: usize) -> Option<Self> {
        self.children().nth(index)
    }

    fn range(self) -> Range<usize> {
        self.range()
    }

    fn name(self) -> &'a str {
        self.kind().name()
    }

    fn node_type(self) -> Option<&'a NodeType> {
        Some(self.node_type())
    }
}

/// One JSON document and its recovered syntax tree.
#[derive(Debug)]
pub struct JsonDocument {
    text: Text,
    nodes: Vec<Node>,
    diagnostic: OnceLock<Option<Diagnostic>>,
    incremental: Option<Box<SyntaxTree>>,
    editor_offsets: Option<NormalizedOffsets>,
    lone_cr_breaks: bool,
    editor_lines: OnceLock<Option<Text>>,
    isolate_ranges: OnceLock<IsolateRanges>,
    node_types: Option<NodeTypes>,
    configured_highlights: OnceLock<Option<ConfiguredHighlights>>,
    configured_folds: OnceLock<bool>,
}

impl JsonDocument {
    /// Parse the original bytes. The whole-document language attachment
    /// projects editor line breaks before parsing instead.
    pub fn parse(text: Text) -> Self {
        Self::parse_with_fragments(text, &[])
    }

    pub(crate) fn parse_editor(text: Text, lone_cr_breaks: bool) -> Self {
        Self::parse_editor_with_reuse(text, None, lone_cr_breaks)
    }

    pub(crate) fn parse_editor_strict(
        text: Text,
        lone_cr_breaks: bool,
    ) -> Result<Self, ParseError> {
        let (tree, offsets) = {
            let input = NormalizedInput::for_text(&text, lone_cr_breaks);
            let tree = parse_raw(&input.text, true)
                .map_err(|error| error.map_offset(|at| input.original_byte(at)))?;
            (tree, input.offsets)
        };
        Ok(Self::finish_parse(
            text,
            Ok(tree),
            Some(offsets),
            lone_cr_breaks,
        ))
    }

    pub(crate) fn uses_lone_cr_breaks(&self) -> bool {
        self.lone_cr_breaks
    }

    /// Apply edits and parse the result. Reuse an unchanged strict prefix and
    /// eligible token decisions in a shifted suffix. The parser can also
    /// skip and share Objects or Arrays of at least 4096 parser bytes in a
    /// verified shifted interior gap. A smaller subtree can qualify if it
    /// spans more than 1024 UTF-16 units, the new parser input is longer than
    /// 4096 units, and the gap has at least 25 unchanged units and an adjacent
    /// unchanged leaf strictly inside the gap on both sides. The document
    /// still builds its service index from the resulting tree. Raw byte
    /// recovery does not reuse recovered nodes. A synchronous editor update
    /// can reuse one proven recovered Object in a restricted revision profile.
    /// Invalid edits leave this document unchanged.
    pub fn reparse(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        let old_len = self.text.len();
        if self.editor_offsets.is_some() {
            let mut document =
                Self::parse_editor_with_reuse(text, Some((self, changes)), self.lone_cr_breaks);
            document.node_types = self.node_types.clone();
            return Ok(document);
        }
        let desc = changes.desc(old_len)?;
        let fragments = if let Some(tree) = &self.incremental {
            desc.gaps()
                .filter(|(old, new)| old.start == 0 || old.start != new.start)
                .map(|(old_range, new_range)| TreeFragment {
                    tree,
                    old_range,
                    new_range,
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(Self::parse_with_fragments(text, &fragments))
    }

    pub fn reuse_stats(&self) -> ReuseStats {
        let mut reuse = self
            .incremental
            .as_deref()
            .map_or_else(ReuseStats::default, SyntaxTree::reuse_stats);
        if let Some(offsets) = &self.editor_offsets {
            reuse.resumed_at = offsets.original_byte(reuse.resumed_at);
        }
        reuse
    }

    /// Consuming token decisions reused in a shifted suffix. This does not
    /// count shared syntax nodes or skipped parser transitions.
    pub fn reused_suffix_actions(&self) -> usize {
        self.incremental
            .as_deref()
            .map_or(0, SyntaxTree::reused_suffix_actions)
    }

    /// Whole JSON subtrees shared and skipped by the native strict parser.
    pub fn reused_subtrees(&self) -> usize {
        self.incremental
            .as_deref()
            .map_or(0, |tree| tree.raw().reused_subtrees())
    }

    /// Whether the winning editor tree shares a recovered Object with the
    /// previous revision. This is not counted as strict subtree reuse.
    #[doc(hidden)]
    pub fn reused_json_recovery(&self) -> bool {
        self.incremental
            .as_deref()
            .is_some_and(|tree| tree.raw().reused_json_recovery())
    }

    fn parse_with_fragments(text: Text, fragments: &[TreeFragment<'_>]) -> Self {
        let tree = lr::PARSER.parse_incremental_json_recovering(text.as_str(), fragments);
        Self::finish_parse(text, tree, None, true)
    }

    fn parse_editor_with_reuse(
        text: Text,
        reuse: Option<(&Self, &ChangeSet)>,
        lone_cr_breaks: bool,
    ) -> Self {
        let (tree, offsets) = {
            let input = NormalizedInput::for_text(&text, lone_cr_breaks);
            let fragments = reuse.map_or_else(Vec::new, |(old, changes)| {
                old.normalized_fragments(changes, text.as_str(), &input)
            });
            let revision = reuse.and_then(|(old, changes)| {
                let tree = old
                    .incremental
                    .as_deref()
                    .filter(|tree| tree.raw().has_json_recovery_candidate())?;
                // The change description is in original byte coordinates.
                // Do not use it for a projected input on either side.
                let Cow::Borrowed(after) = &input.text else {
                    return None;
                };
                let Cow::Borrowed(before) =
                    NormalizedInput::for_text(&old.text, lone_cr_breaks).text
                else {
                    return None;
                };
                let desc = changes.desc(before.len()).ok()?;
                Some(lr::PARSER.parse_json_attachment_revision(
                    after,
                    &fragments,
                    (tree, before, &desc),
                ))
            });
            let tree = revision.unwrap_or_else(|| {
                lr::PARSER.parse_incremental_json_recovering(&input.text, &fragments)
            });
            (tree, input.offsets)
        };
        Self::finish_parse(text, tree, Some(offsets), lone_cr_breaks)
    }

    fn normalized_fragments<'a>(
        &'a self,
        changes: &ChangeSet,
        source: &str,
        input: &NormalizedInput<'_>,
    ) -> Vec<TreeFragment<'a>> {
        let (Some(tree), Some(old_offsets)) = (&self.incremental, &self.editor_offsets) else {
            return Vec::new();
        };
        let old_len = self.text.len();
        let mut fragments = NormalizedEdges::new(tree, old_len, changes).fragments(
            source,
            input.text.len(),
            |at| input.normalized_byte(at),
        );
        let Ok(desc) = changes.desc(old_len) else {
            return fragments;
        };
        for (old, new) in desc.gaps() {
            if old.start == 0 || new.start == 0 || old.end == old_len || new.end == source.len() {
                continue;
            }
            let unchanged = &source[new.clone()];
            // An edit can join or split CRLF at either edge of the gap.
            let start = usize::from(unchanged.starts_with('\n'));
            let end = usize::from(unchanged.ends_with('\r'));
            if start + end >= new.len() {
                continue;
            }
            let old_range = old_offsets.normalized_byte(old.start + start)
                ..old_offsets.normalized_byte(old.end - end);
            let new_range =
                input.normalized_byte(new.start + start)..input.normalized_byte(new.end - end);
            if old_range.start != new_range.start && old_range.len() == new_range.len() {
                fragments.push(TreeFragment {
                    tree,
                    old_range,
                    new_range,
                });
            }
        }
        fragments
    }

    fn finish_parse(
        text: Text,
        tree: Result<SyntaxTree, ParseError>,
        editor_offsets: Option<NormalizedOffsets>,
        lone_cr_breaks: bool,
    ) -> Self {
        let (nodes, diagnostic, incremental) = if let Ok(tree) = tree {
            let mut nodes = lr::nodes(&tree);
            if let Some(offsets) = &editor_offsets {
                for node in &mut nodes {
                    node.range = offsets.original_byte(node.range.start)
                        ..offsets.original_byte(node.range.end);
                }
            }
            // Diagnostic positions do not depend on Lezer's recovery markers.
            let diagnostic = if nodes.iter().any(|node| node.kind == JsonNodeKind::Error) {
                OnceLock::new()
            } else {
                OnceLock::from(None)
            };
            let incremental = tree.has_incremental_state().then(|| Box::new(tree));
            (nodes, diagnostic, incremental)
        } else {
            let (nodes, diagnostic) = parser::parse(text.as_str());
            (nodes, OnceLock::from(diagnostic), None)
        };
        Self::from_nodes(
            text,
            nodes,
            diagnostic,
            incremental,
            editor_offsets,
            lone_cr_breaks,
        )
    }

    pub(in crate::language) fn from_published_tree(
        text: Text,
        tree: &SyntaxTree,
        lone_cr_breaks: bool,
    ) -> Self {
        Self::from_projected_tree(text, tree, lone_cr_breaks, |at| at)
    }

    pub(in crate::language) fn from_projected_tree(
        text: Text,
        tree: &SyntaxTree,
        lone_cr_breaks: bool,
        map: impl Fn(usize) -> usize,
    ) -> Self {
        let mut nodes = lr::nodes(tree);
        for node in &mut nodes {
            node.range = map(node.range.start)..map(node.range.end);
        }
        let document = Self::from_nodes(text, nodes, OnceLock::new(), None, None, lone_cr_breaks);
        document.with_node_types(
            tree.configured_node_types()
                .expect("configured viewport rows")
                .clone(),
        )
    }

    fn from_nodes(
        text: Text,
        nodes: Vec<Node>,
        diagnostic: OnceLock<Option<Diagnostic>>,
        incremental: Option<Box<SyntaxTree>>,
        editor_offsets: Option<NormalizedOffsets>,
        lone_cr_breaks: bool,
    ) -> Self {
        Self {
            text,
            nodes,
            diagnostic,
            incremental,
            editor_offsets,
            lone_cr_breaks,
            editor_lines: OnceLock::new(),
            isolate_ranges: OnceLock::new(),
            node_types: None,
            configured_highlights: OnceLock::new(),
            configured_folds: OnceLock::new(),
        }
    }

    pub(crate) fn with_node_types(mut self, node_types: NodeTypes) -> Self {
        self.node_types = Some(node_types);
        self
    }

    pub(super) fn has_configured_folds(&self) -> bool {
        *self
            .configured_folds
            .get_or_init(|| self.node_types().has_different_folds(stock_node_types()))
    }

    pub(crate) fn node_types(&self) -> &NodeTypes {
        match &self.node_types {
            Some(types) => types,
            None => stock_node_types(),
        }
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Text for syntax line queries. Treat lone CR as a break unless the
    /// editor attachment uses an explicit separator. [`Self::text`] retains
    /// all source bytes; either line view keeps the original byte offsets.
    pub fn syntax_lines(&self) -> &Text {
        if !self.lone_cr_breaks || self.text.has_explicit_lines() {
            return &self.text;
        }
        self.editor_lines
            .get_or_init(|| editor_lines(self.text.as_str()))
            .as_ref()
            .unwrap_or(&self.text)
    }

    /// The root spans the full document, including skipped whitespace.
    pub fn root(&self) -> JsonNode<'_> {
        JsonNode {
            document: self,
            id: 0,
        }
    }

    /// All nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = JsonNode<'_>> {
        (0..self.nodes.len()).map(|id| JsonNode { document: self, id })
    }

    /// Resolve the deepest node at a byte position. Select a side to
    /// include nodes whose end or start is exactly at that position.
    pub fn node_at(&self, position: usize, side: Option<Assoc>) -> Option<JsonNode<'_>> {
        if !self.text.is_char_boundary(position) {
            return None;
        }
        node_path(&self.nodes, position, |node| contains(node, position, side))
            .last()
            .map(|id| JsonNode { document: self, id })
    }

    /// Highlight spans clipped to the requested range. Return `None` if either
    /// endpoint is invalid or the range is reversed.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text.slice(range.clone())?;
        let configured = self
            .configured_highlights
            .get_or_init(|| {
                self.node_types
                    .as_ref()
                    .filter(|types| types.has_different_styles(stock_node_types()))
                    .map(|_| ConfiguredHighlights::build(self.root()))
            })
            .as_ref();
        let stock = configured
            .is_none()
            .then(|| self.stock_highlights(range.clone()));
        let configured = configured.map(|spans| spans.clipped(range));
        Some(
            stock
                .into_iter()
                .flatten()
                .chain(configured.into_iter().flatten()),
        )
    }

    fn stock_highlights(&self, range: Range<usize>) -> impl Iterator<Item = HighlightSpan<'_>> {
        // Only the last node that starts before the range can be a styled
        // leaf that overlaps its start. All other styled nodes start inside it.
        let first = self
            .nodes
            .partition_point(|node| node.range.start < range.start)
            .saturating_sub(1);
        let end = self
            .nodes
            .partition_point(|node| node.range.start < range.end);
        self.nodes[first..end].iter().filter_map(move |node| {
            let tags = node.kind.highlight()?;
            let start = node.range.start.max(range.start);
            let end = node.range.end.min(range.end);
            (start < end).then_some(HighlightSpan {
                range: start..end,
                tags,
            })
        })
    }

    /// Build `cm-iso` marks for nodes with a configured isolation direction.
    /// By default, strings and property names use automatic direction. The
    /// viewport selects full nodes without clipping. Default options restrict
    /// marks to RTL line ranges. Empty recovery nodes supply no mark.
    ///
    /// Return [`EditError::InvalidRange`] for viewport endpoints outside this
    /// document or between UTF-8 bytes of a character.
    ///
    /// This method installs no extension. Use the result at lowest precedence
    /// in [`crate::view::bidi::BIDI_ISOLATED_RANGES`] and as outer decorations on
    /// the same text snapshot. Refresh after document, viewport, or direction changes.
    pub fn bidi_isolate_marks(
        &self,
        viewport: &Viewport,
        options: BidiIsolateOptions,
    ) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
        let ranges = self
            .isolate_ranges
            .get_or_init(|| IsolateRanges::new(self.isolate_nodes()));
        ranges.marks(&self.text, self.syntax_lines(), viewport, options)
    }

    pub(super) fn isolate_nodes(&self) -> impl Iterator<Item = (Range<usize>, Isolation)> + '_ {
        let configured = self
            .node_types
            .as_ref()
            .is_some_and(|types| !types.same_set(stock_node_types()));
        self.nodes().filter_map(move |node| {
            let direction = if configured {
                (*node.node_type().prop(&ISOLATE)?)?
            } else {
                node.kind()
                    .isolates_direction()
                    .then_some(Isolation::Auto)?
            };
            Some((node.range(), direction))
        })
    }

    /// Find a stock fold that begins in the supplied line bounds and continues
    /// past their end. Keep an inner fold if its ancestor begins before the
    /// supplied start, even if that ancestor's fold begins within the bounds.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.text.slice(line_start..line_end)?;
        let inner = self.node_at(line_end, Some(Assoc::After))?;
        fold_on_line(
            std::iter::successors(Some(inner), |node| node.parent()),
            line_start..line_end,
            JsonNode::range,
            JsonNode::fold_range,
        )
    }

    /// Query syntax indentation at a UTF-8 byte position, including configured
    /// node strategies. Return `None` for an invalid position or no column.
    pub fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        self.indentation_with_state(None, position, settings, options)
    }

    pub(super) fn indentation_with_state(
        &self,
        state: Option<&EditorState>,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        self.syntax_indentation(state, position, settings, options, Some(0))
    }

    pub(super) fn syntax_indentation(
        &self,
        state: Option<&EditorState>,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
        fallback: Option<usize>,
    ) -> Option<usize> {
        let lines = IndentContext::new(self.syntax_lines(), position, settings, options)?;
        indent::indentation(LrSyntaxNode::json(self.root()), state, &lines, fallback)
    }

    /// The first syntax diagnostic from the local parser, if any. It does not
    /// depend on where Lezer recovers. Its range is empty and uses UTF-8 byte
    /// offsets. Its position and message can differ from [`json_parse_linter`].
    pub fn diagnostic(&self) -> Option<&Diagnostic> {
        self.diagnostic
            .get_or_init(|| parser::diagnostic(self.text.as_str()))
            .as_ref()
    }
}

fn fold_bounds(nodes: &[Node], node: usize) -> Option<Range<usize>> {
    let data = &nodes[node];
    if !matches!(data.kind, JsonNodeKind::Object | JsonNodeKind::Array) {
        return None;
    }
    fold_inside(nodes, node)
}

fn fold_inside(nodes: &[Node], node: usize) -> Option<Range<usize>> {
    let data = &nodes[node];
    let first = &nodes[*data.children.first()?];
    let last = &nodes[*data.children.last()?];
    (first.range.end < last.range.start).then(|| {
        let end = if last.kind == JsonNodeKind::Error {
            data.range.end
        } else {
            last.range.start
        };
        first.range.end..end
    })
}

fn contains(node: &Node, position: usize, side: Option<Assoc>) -> bool {
    let Range { start, end } = node.range;
    start < end
        && match side {
            Some(Assoc::Before) => start < position && position <= end,
            Some(Assoc::After) => start <= position && position < end,
            None => start < position && position < end,
        }
}

fn node_path<'a>(
    nodes: &'a [Node],
    position: usize,
    contains: impl Fn(&Node) -> bool + 'a,
) -> impl Iterator<Item = usize> + 'a {
    let mut next = Some(0);
    std::iter::from_fn(move || {
        let node = next?;
        let children = &nodes[node].children;
        let start = children.partition_point(|&id| nodes[id].range.end < position);
        next = children[start..]
            .iter()
            .copied()
            .take_while(|&id| nodes[id].range.start <= position)
            .find(|&id| contains(&nodes[id]));
        Some(node)
    })
}

impl CloseBracketSyntax for JsonDocument {
    fn resolve(&self, pos: usize, side: Option<Assoc>) -> Option<usize> {
        self.node_at(pos, side).map(|node| node.id)
    }

    fn range(&self, node: usize) -> Range<usize> {
        self.nodes[node].range.clone()
    }

    fn parent(&self, node: usize) -> Option<usize> {
        self.nodes[node].parent
    }

    fn first_child(&self, node: usize) -> Option<usize> {
        self.nodes[node].children.first().copied()
    }
}

/// Validate strict JSON and report at most one error with an empty range.
///
/// The upstream linter forwards the host engine's `JSON.parse` error message.
/// This native linter uses deterministic wording based on common V8 errors,
/// not the exact wording of every engine or V8 version. Errors without a
/// reported position use `0`, as upstream does. Text quoted in a message
/// cannot supply a position. Unpaired UTF-16 units in excerpts become `�`.
///
/// The range is a UTF-8 byte offset in the original input. Messages print a
/// zero-based UTF-16 position and a one-based line and UTF-16 column. The input
/// keeps all line endings. A CRLF counts as two units in the position and one
/// line break. A lone CR also counts as a line break in messages. CodeMirror's
/// default state normalizes both forms to LF before it calls `JSON.parse`.
pub fn json_parse_linter(text: &Text) -> Vec<Diagnostic> {
    linter::diagnostic(text.as_str()).into_iter().collect()
}

/// An error from [`json_parse_linter_utf16`]. The message can contain lone
/// surrogates. Both diagnostic endpoints equal `position`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JsonUnitDiagnostic {
    pub position: isize,
    pub message: Vec<u16>,
}

/// Validate lossless text with the pinned `jsonParseLinter` position rules
/// and V8-style message wording. Stored breaks become LF. Content units,
/// including CR, LF, and lone surrogates, remain unchanged.
///
/// Like the pin, this can read coordinates from quoted excerpts. The position
/// can bisect a surrogate pair or be `-1` for line 1, column 0. An excerpt
/// that names a nonexistent line returns [`EditError::InvalidRange`]. Use
/// [`json_parse_linter`] for byte ranges that cannot come from excerpts.
pub fn json_parse_linter_utf16(
    text: &crate::utf16::Text,
) -> Result<Option<JsonUnitDiagnostic>, EditError> {
    linter::unit_diagnostic(text)
}

/// Validate a default editor document with one LF per logical line break.
/// Keep diagnostic ranges in the original UTF-8 bytes. As in
/// [`json_parse_linter`], only the validator supplies a diagnostic position,
/// never source text quoted in a message.
pub fn json_editor_linter(text: &Text) -> Vec<Diagnostic> {
    lint_normalized(NormalizedInput::new(text.as_str()))
}

/// Validate the logical document of an editor state. Use LF for stored line
/// breaks and preserve content CR when the state has an explicit separator.
/// The diagnostic range is in byte offsets into [`EditorState::text`].
pub fn json_state_linter(state: &EditorState) -> Vec<Diagnostic> {
    lint_normalized(NormalizedInput::for_state(state))
}

fn lint_normalized(input: NormalizedInput<'_>) -> Vec<Diagnostic> {
    linter::diagnostic(&input.text)
        .map(|mut diagnostic| {
            let range = diagnostic.range;
            diagnostic.range = input.original_byte(range.start)..input.original_byte(range.end);
            diagnostic
        })
        .into_iter()
        .collect()
}

fn trim_js_space(text: &str) -> &str {
    text.trim_start_matches(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
}
