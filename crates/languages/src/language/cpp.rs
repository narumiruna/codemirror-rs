//! Native C and C++ editor services from `@codemirror/lang-cpp` 6.0.3 and
//! `@lezer/cpp` 1.1.6. See `docs/licenses/codemirror-lang-cpp.txt`.
//!
//! The document uses the published grammar and shared bounded LR/GLR runtime.
//! Strict LR parses can reuse a validated prefix checkpoint. GLR and recovery
//! start from scratch. For small malformed documents, bounded Lezer recovery
//! can retain a private strict prefix checkpoint for the next edit. A local
//! fallback can close unfinished nodes, skip one character, or keep a prefix.
//! C and C++ use the same grammar; no preprocessor runs. Byte documents use
//! UTF-8 byte ranges. [`CppUnitSyntax`] uses exact UTF-16 document ranges.
//! Lossless editors can opt in to bounded state prefixes and host-driven idle
//! work with [`crate::language_data::CppLanguage::stock_viewport_extension_utf16`].
//!
//! Comment folds count a recorded CRLF ending as one UTF-16 unit. A content
//! CR before a stored LF counts separately. Configured highlights and
//! published quote input accept the byte boundary between those two stored
//! characters. Fold endpoints cannot split a UTF-8 scalar.

use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

use crate::{
    Assoc, ChangeSet, EditError, EditorState, RangeSet, Text,
    commands::CommentTokens,
    language_data::CloseBracketData,
    view::{MarkDecoration, Viewport},
};

use super::{
    BidiIsolateOptions, HighlightSpan, IndentOptions, LanguageData, StreamSettings,
    bidi::IsolateRanges,
    lezer::{
        CLOSED_BY, ConfiguredHighlights, ISOLATE, LrPublication, NodeType, NodeTypes, ParseError,
        ReuseStats, StyledNode, SyntaxTree,
    },
};

mod brackets;
mod highlight;
mod indent;
mod job;
mod kind;
mod parser;
mod recovery;
mod tables;
mod tokens;
mod unit_indent;
mod unit_syntax;

pub(crate) use brackets::published_quote_syntax;
pub use job::{CppParseJob, CppParseOutput, CppParseStep, CppUnitParseJob};
pub use kind::CppNodeKind;
pub use parser::parse_raw_utf16;
pub(crate) use parser::{parse_raw, parse_raw_utf16_ranges, stock_data_facet, stock_node_types};
pub(in crate::language) use unit_syntax::unit_syntax_field;
pub use unit_syntax::{
    CppUnitClockScheduler, CppUnitIdleClock, CppUnitIdleStep, CppUnitIdleWork, CppUnitScheduler,
    CppUnitSyntax, CppUnitViewport, CppUnitViewportError, cpp_syntax_utf16,
};
pub(crate) use unit_syntax::{CppUnitMode, install_cpp_utf16};

/// Plan C and C++ bidi isolation marks from the published viewport syntax.
/// Configured rows apply; private stages and uncovered nodes do not supply
/// marks. The caller owns the visible ranges and painting.
pub fn viewport_bidi_isolate_marks(
    state: &EditorState,
    viewport: &Viewport,
    options: BidiIsolateOptions,
) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
    let Some((doc, output)) = LrPublication::cpp_document(state) else {
        return Ok(Arc::new(RangeSet::empty()));
    };
    output.covered_bidi_marks(doc.bidi_isolate_marks(viewport, options))
}

pub const NAME: &str = "cpp";
pub const LINE_COMMENT: &str = "//";
pub const BLOCK_COMMENT: (&str, &str) = ("/*", "*/");
pub const STRING_PREFIXES: [&str; 9] = ["L", "u", "U", "u8", "LR", "UR", "uR", "u8R", "R"];

pub(crate) fn language_data() -> LanguageData {
    LanguageData::default()
        .with(
            "commentTokens",
            CommentTokens {
                line: Some(LINE_COMMENT),
                block: Some(BLOCK_COMMENT),
            },
        )
        .with("indentOnInput", indent_on_input as fn(&str) -> bool)
        .with(
            "closeBrackets",
            CloseBracketData {
                string_prefixes: &STRING_PREFIXES,
                ..Default::default()
            },
        )
}

/// Whether the text from the start of the line to the cursor triggers reindentation.
pub fn indent_on_input(line_prefix: &str) -> bool {
    matches!(trim_js_space(line_prefix), "case " | "default:" | "{" | "}")
}

fn trim_js_space(text: &str) -> &str {
    text.trim_start_matches(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
}

#[derive(Debug)]
struct Node {
    term: u16,
    range: Range<usize>,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// A borrowed grammar node. An empty error node can mark missing syntax.
#[derive(Clone, Copy, Debug)]
pub struct CppNode<'a> {
    doc: &'a CppDocument,
    id: usize,
}

impl<'a> CppNode<'a> {
    fn data(self) -> &'a Node {
        &self.doc.nodes[self.id]
    }

    pub(super) fn same_tree(self, other: Self) -> bool {
        std::ptr::eq(self.doc, other.doc)
    }

    pub fn kind(self) -> CppNodeKind {
        CppNodeKind::from_term(self.data().term)
    }

    /// The exact grammar row. Synthetic recovery markers use the error row.
    pub fn node_type(self) -> &'a NodeType {
        self.doc
            .node_types
            .get(self.data().term)
            .expect("C++ nodes use grammar rows")
    }

    pub fn range(self) -> Range<usize> {
        self.data().range.clone()
    }

    pub fn parent(self) -> Option<Self> {
        self.data().parent.map(|id| Self { id, ..self })
    }

    /// Direct children in source order. Whitespace and anonymous grammar terms are omitted.
    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.data()
            .children
            .iter()
            .map(move |&id| Self { id, ..self })
    }

    /// The fold range for a node with an upstream fold rule.
    pub fn fold_range(self) -> Option<Range<usize>> {
        use CppNodeKind::*;
        let range = &self.data().range;
        if self.kind() == BlockComment {
            // Upstream removes two UTF-16 units at the end, even when the
            // terminator is missing. Do not split CRLF or a surrogate pair.
            let start = range.start + 2;
            let mut end = range.end;
            let mut units = 2usize;
            let text = self.doc.text();
            while units != 0 && end > start {
                if text.splits_raw_crlf(end - 1) {
                    end -= 2;
                    units -= 1;
                } else {
                    let ch = text.as_str()[..end].chars().next_back()?;
                    end -= ch.len_utf8();
                    units = units.checked_sub(ch.len_utf16())?;
                }
            }
            return (units == 0).then_some(start..end);
        }
        if !(matches!(
            self.kind(),
            CompoundStatement | EnumeratorList | FieldDeclarationList | InitializerList
        ) || self.kind().name() == "DeclarationList")
        {
            return None;
        }
        let first = self.children().next()?;
        let last = self.children().next_back()?;
        let start = first.data().range.end;
        (start < last.data().range.start).then(|| {
            start..if last.kind() == Error {
                range.end
            } else {
                last.data().range.start
            }
        })
    }
}

impl<'a> StyledNode<'a> for CppNode<'a> {
    fn child(self, index: usize) -> Option<Self> {
        Some(Self {
            id: *self.data().children.get(index)?,
            ..self
        })
    }

    fn range(self) -> Range<usize> {
        self.range()
    }

    fn name(self) -> &'a str {
        self.node_type().name()
    }

    fn node_type(self) -> Option<&'a NodeType> {
        Some(self.node_type())
    }
}

/// A C or C++ document and its native syntax tree.
#[derive(Debug)]
pub struct CppDocument {
    text: Text,
    editor_lines: Option<Text>,
    lone_cr_breaks: bool,
    nodes: Vec<Node>,
    node_types: NodeTypes,
    isolate_ranges: OnceLock<IsolateRanges>,
    highlights: Vec<HighlightSpan<'static>>,
    configured_highlights: OnceLock<Option<ConfiguredHighlights>>,
    parse_kind: parser::ParseKind,
    strict: Option<Box<parser::Cache>>,
}

impl CppDocument {
    pub fn parse(text: Text) -> Self {
        Self::parse_editor(text, true)
    }

    pub(crate) fn parse_editor(text: Text, lone_cr_breaks: bool) -> Self {
        Self::parse_with_prefix(text, None, lone_cr_breaks)
    }

    /// Apply byte edits and parse the result. Reuse a validated LR checkpoint
    /// before the first edit when possible. A recovered tree can keep strict
    /// checkpoints but does not reuse recovered nodes. GLR keeps no checkpoints.
    /// Invalid edits leave this document unchanged.
    pub fn reparse(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        let end = changes
            .changes()
            .next()
            .map_or(text.len(), |(range, _)| range.start);
        let prefix = self.strict.as_deref().map(|cache| (cache, end));
        Ok(Self::parse_with_prefix(text, prefix, self.lone_cr_breaks)
            .with_node_types(self.node_types.clone()))
    }

    /// LR reuse in the last parse. The resume offset is in original UTF-8 bytes,
    /// including CRLF. GLR and recovery report no reuse. Native nodes and
    /// highlights are rebuilt.
    pub fn reuse_stats(&self) -> ReuseStats {
        self.strict
            .as_deref()
            .map_or_else(ReuseStats::default, |cache| cache.reuse)
    }

    pub(crate) fn parse_editor_strict(
        text: Text,
        lone_cr_breaks: bool,
    ) -> Result<Self, ParseError> {
        let nodes = parser::parse_editor_strict(&text, lone_cr_breaks)?;
        Ok(Self::from_parse(
            text,
            nodes,
            parser::ParseKind::Complete,
            None,
            lone_cr_breaks,
        ))
    }

    pub(crate) fn uses_lone_cr_breaks(&self) -> bool {
        self.lone_cr_breaks
    }

    pub(crate) fn node_types(&self) -> &NodeTypes {
        &self.node_types
    }

    pub(crate) fn with_node_types(mut self, rows: NodeTypes) -> Self {
        self.node_types = rows;
        self.isolate_ranges.take();
        self.configured_highlights.take();
        self
    }

    fn parse_with_prefix(
        text: Text,
        prefix: Option<(&parser::Cache, usize)>,
        lone_cr_breaks: bool,
    ) -> Self {
        let (nodes, parse_kind, strict) = parser::parse(&text, prefix, lone_cr_breaks);
        Self::from_parse(text, nodes, parse_kind, strict, lone_cr_breaks)
    }

    fn from_parse(
        text: Text,
        nodes: Vec<Node>,
        parse_kind: parser::ParseKind,
        strict: Option<parser::Cache>,
        lone_cr_breaks: bool,
    ) -> Self {
        let mut doc = Self {
            editor_lines: (lone_cr_breaks && !text.has_explicit_lines())
                .then(|| super::line_projection::editor_lines(text.as_str()))
                .flatten(),
            lone_cr_breaks,
            text,
            nodes,
            node_types: stock_node_types().clone(),
            isolate_ranges: OnceLock::new(),
            highlights: Vec::new(),
            configured_highlights: OnceLock::new(),
            parse_kind,
            strict: strict.map(Box::new),
        };
        doc.highlights = highlight::collect(doc.root());
        doc
    }

    pub(in crate::language) fn from_published_tree(
        text: Text,
        tree: &SyntaxTree,
        lone_cr_breaks: bool,
    ) -> Self {
        Self::from_parse(
            text,
            parser::published_nodes(tree),
            parser::ParseKind::Complete,
            None,
            lone_cr_breaks,
        )
        .with_node_types(
            tree.configured_node_types()
                .expect("configured viewport rows")
                .clone(),
        )
    }

    /// Whether strict parsing and GLR failed to parse the document.
    pub fn is_recovered(&self) -> bool {
        self.parse_kind != parser::ParseKind::Complete
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Logical editor lines in original byte coordinates. Only raw text with
    /// the default policy maps lone CR to LF at the same byte offset.
    pub fn syntax_lines(&self) -> &Text {
        self.editor_lines.as_ref().unwrap_or(&self.text)
    }

    /// The root covers all text, including skipped whitespace.
    pub fn root(&self) -> CppNode<'_> {
        CppNode { doc: self, id: 0 }
    }

    /// All nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl Iterator<Item = CppNode<'_>> {
        let mut pending = vec![self.root()];
        std::iter::from_fn(move || {
            let node = pending.pop()?;
            pending.extend(node.children().rev());
            Some(node)
        })
    }

    /// Collect isolation marks for verified grammar rows in this viewport.
    /// A configured row can set, replace, or remove a direction. Returned
    /// ranges use original byte offsets and cover complete syntax nodes.
    pub fn bidi_isolate_marks(
        &self,
        viewport: &Viewport,
        options: BidiIsolateOptions,
    ) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
        let ranges = self.isolate_ranges.get_or_init(|| {
            IsolateRanges::new(self.nodes().filter_map(|node| {
                let direction = (*node.node_type().prop(&ISOLATE)?)?;
                Some((node.range(), direction))
            }))
        });
        ranges.marks(&self.text, self.syntax_lines(), viewport, options)
    }

    /// Highlight spans clipped to the byte range, or `None` for an invalid range.
    /// Use configured style rules on ordered grammar rows. Keep stock highlights
    /// for local fallback trees or overlapping recovery nodes.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text.slice(range.clone())?;
        let configured = self
            .configured_highlights
            .get_or_init(|| highlight::configured(self))
            .as_ref();
        let stock = if configured.is_some() || range.is_empty() {
            &[]
        } else {
            let first = self
                .highlights
                .partition_point(|span| span.range.end <= range.start);
            let end = self
                .highlights
                .partition_point(|span| span.range.start < range.end);
            &self.highlights[first..end]
        };
        let clip = range.clone();
        Some(
            configured
                .into_iter()
                .flat_map(move |highlights| highlights.clipped(clip.clone()))
                .chain(stock.iter().map(move |span| HighlightSpan {
                    range: span.range.start.max(range.start)..span.range.end.min(range.end),
                    tags: span.tags,
                })),
        )
    }

    /// Find a fold that starts on this line and continues after its end.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.text.slice(line_start..line_end)?;
        let inner = self.path(line_end, Some(Assoc::After)).last()?;
        let mut found = None;
        for node in std::iter::successors(Some(inner), |node| node.parent()) {
            if found.is_some() && node.data().range.start < line_start {
                break;
            }
            if let Some(range) = node.fold_range()
                && (line_start..=line_end).contains(&range.start)
                && line_end < range.end
            {
                found = Some(range);
            }
        }
        found
    }

    /// Return the indentation in columns, or `None` to preserve it or if the position is invalid.
    pub fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        indent::indentation(self, position, settings, options)
    }

    pub(super) fn service_root(&self) -> Option<super::lezer::LrSyntaxNode<'_>> {
        (self.parse_kind != parser::ParseKind::Fallback)
            .then(|| super::lezer::LrSyntaxNode::cpp(self.root()))
    }

    pub(super) fn indentation_in_state(
        &self,
        state: &EditorState,
        lines: &super::IndentContext<'_>,
    ) -> Option<usize> {
        let at = lines.position();
        if self.text.splits_raw_crlf(at) {
            return None;
        }
        use super::lezer::indent as lr;
        let rows = &self.node_types;
        let stock = stock_node_types();
        if !rows.same_set(stock)
            && let Some(root) = self.service_root()
            && (lr::changed_indent_rows(rows, stock)
                || rows
                    .iter()
                    .zip(stock.iter())
                    .any(|(row, original)| row.prop(&CLOSED_BY) != original.prop(&CLOSED_BY)))
        {
            return lr::indentation(root, Some(state), lines, Some(0));
        }
        self.indentation(at, lines.settings(), lines.options())
    }

    pub(super) fn path(
        &self,
        position: usize,
        side: Option<Assoc>,
    ) -> impl Iterator<Item = CppNode<'_>> {
        let mut next = Some(self.root());
        std::iter::from_fn(move || {
            let node = next?;
            let children = &node.data().children;
            let index = children.partition_point(|&id| {
                let end = self.nodes[id].range.end;
                end < position || (end == position && side != Some(Assoc::Before))
            });
            next = children.get(index).and_then(|&id| {
                let range = &self.nodes[id].range;
                (!range.is_empty()
                    && (range.start < position
                        || (side == Some(Assoc::After) && range.start == position)))
                    .then_some(CppNode { id, ..node })
            });
            Some(node)
        })
    }
}
