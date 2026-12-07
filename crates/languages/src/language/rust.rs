//! Native Rust language support based on `@codemirror/lang-rust` 6.0.2 and
//! `@lezer/rust` 1.0.3. See `docs/licenses/codemirror-lang-rust.txt`.
//!
//! Strict LR parses of the pinned grammar can reuse a validated prefix
//! checkpoint. GLR and bounded recovery start from scratch. For syntax errors
//! in inputs of at most 16 KiB, recovery can keep strict prefix checkpoints for
//! a later edit. For inputs of at most 128 KiB, synchronous recovery can make
//! one strict retry for a struct with a missing `>` just before its field list.
//! Above 16 KiB, the failing parser state must allow a type closer. The retry
//! does not keep checkpoints. A local token tree serves as the fallback.
//! Recovery can differ from upstream. Byte APIs use original UTF-8 offsets.
//!
//! For whole-document lossless editors, opt in with
//! [`crate::language_data::RustLanguage::stock_viewport_extension_utf16`].
//! It publishes an initial prefix and a bounded prefix after each edit.
//! Drive background work with [`RustUnitClockScheduler`]. Syntax services
//! read the published tree, not private parser work.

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
        ConfiguredHighlights, ISOLATE, LrPublication, NodeType, NodeTypes, ParseError, ReuseStats,
        StyledNode, SyntaxTree,
    },
};

mod brackets;
mod highlight;
pub(super) mod indent;
mod job;
mod kind;
mod lr;
mod recovery;
mod tables;
mod tokens;
mod unit_syntax;

pub(crate) use brackets::published_quote_syntax;
pub use job::{RustParseJob, RustParseOutput, RustParseStep, RustUnitParseJob};
pub use kind::RustNodeKind;
pub use lr::parse_raw_utf16;
pub(crate) use lr::{parse_raw, parse_raw_utf16_ranges, stock_data_facet, stock_node_types};
pub(super) use unit_syntax::unit_syntax_field;
pub use unit_syntax::{
    RustUnitClockScheduler, RustUnitIdleClock, RustUnitIdleStep, RustUnitIdleWork, RustUnitSyntax,
    RustUnitViewport, RustUnitViewportError, rust_syntax_utf16,
};
pub(crate) use unit_syntax::{RustUnitMode, install_rust_utf16};

/// Install the stock Rust language and its timed parse worker.
pub fn rust_extension_utf16() -> crate::utf16::Extension {
    crate::language_data::rust_language().viewport_with_budget(super::lezer::timed::stock_budget())
}

/// Plan Rust isolation marks from the published viewport syntax and its
/// configured rows. A private stage or uncovered node cannot supply a mark.
/// The host supplies visible ranges and draws the result.
pub fn viewport_bidi_isolate_marks(
    state: &EditorState,
    viewport: &Viewport,
    options: BidiIsolateOptions,
) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
    let Some((doc, output)) = LrPublication::rust_document(state) else {
        return Ok(Arc::new(RangeSet::empty()));
    };
    output.covered_bidi_marks(doc.bidi_isolate_marks(viewport, options))
}

/// The upstream language name.
pub const NAME: &str = "rust";
pub const LINE_COMMENT: &str = "//";
pub const BLOCK_COMMENT: (&str, &str) = ("/*", "*/");
pub const STRING_PREFIXES: [&str; 3] = ["b", "r", "br"];

pub(crate) fn language_data() -> LanguageData {
    LanguageData::default()
        .with(
            "commentTokens",
            CommentTokens {
                line: Some(LINE_COMMENT),
                block: Some(BLOCK_COMMENT),
            },
        )
        .with(
            "closeBrackets",
            CloseBracketData {
                string_prefixes: &STRING_PREFIXES,
                ..Default::default()
            },
        )
        .with("indentOnInput", indent_on_input as fn(&str) -> bool)
}

/// Whether the line from its start to the cursor triggers reindentation.
pub fn indent_on_input(line_prefix: &str) -> bool {
    matches!(trim_js_space(line_prefix), "{" | "}")
}

fn trim_js_space(text: &str) -> &str {
    text.trim_start_matches(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
}

#[derive(Debug)]
struct Node {
    kind: RustNodeKind,
    term: Option<u16>,
    range: Range<usize>,
    parent: Option<usize>,
    children: Vec<usize>,
    statement: bool,
}

/// A borrowed Rust syntax node. An empty error range marks missing syntax.
#[derive(Clone, Copy, Debug)]
pub struct RustNode<'a> {
    text: &'a Text,
    nodes: &'a [Node],
    node_types: &'a NodeTypes,
    id: usize,
}

impl<'a> RustNode<'a> {
    fn data(self) -> &'a Node {
        &self.nodes[self.id]
    }

    pub(super) fn same_tree(self, other: Self) -> bool {
        std::ptr::eq(self.nodes, other.nodes)
    }

    pub fn kind(self) -> RustNodeKind {
        self.data().kind
    }

    /// The exact grammar row. Local fallback nodes without a known term
    /// have no row.
    pub fn node_type(self) -> Option<&'a NodeType> {
        self.node_types.get(self.data().term?)
    }

    pub fn range(self) -> Range<usize> {
        self.data().range.clone()
    }

    pub fn parent(self) -> Option<Self> {
        self.data().parent.map(|id| Self { id, ..self })
    }

    /// Direct children in source order, excluding whitespace.
    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.data()
            .children
            .iter()
            .map(move |&id| Self { id, ..self })
    }

    /// The fold range for a node with an upstream fold rule.
    pub fn fold_range(self) -> Option<Range<usize>> {
        let name = self.kind().name();
        if self.kind() == RustNodeKind::BlockComment {
            // The pinned language subtracts two logical UTF-16 units even
            // on an unfinished comment. Do not expose half of a scalar.
            let range = &self.data().range;
            let start = range.start + 2;
            let mut end = range.end;
            let mut units = 2usize;
            while units != 0 {
                let ch = self.text.slice(range.start..end)?.chars().next_back()?;
                units = units.checked_sub(ch.len_utf16())?;
                end -= ch.len_utf8();
                if ch == '\n' && end > range.start && self.text.splits_raw_crlf(end) {
                    end -= 1;
                }
            }
            return (start <= end).then_some(start..end);
        }
        if !(name.ends_with("Block") || name.ends_with("edTokens") || name.ends_with("List")) {
            return None;
        }
        let first = self.children().next()?;
        let last = self.children().next_back()?;
        let start = first.data().range.end;
        (start < last.data().range.start).then(|| {
            start..if last.kind() == RustNodeKind::Error {
                self.data().range.end
            } else {
                last.data().range.start
            }
        })
    }
}

impl<'a> StyledNode<'a> for RustNode<'a> {
    fn child(self, index: usize) -> Option<Self> {
        self.data()
            .children
            .get(index)
            .map(|&id| Self { id, ..self })
    }

    fn range(self) -> Range<usize> {
        self.range()
    }

    fn name(self) -> &'a str {
        self.node_type()
            .map_or_else(|| self.kind().name(), NodeType::name)
    }

    fn node_type(self) -> Option<&'a NodeType> {
        self.node_type()
    }
}

/// A Rust document and its native syntax tree.
#[derive(Debug)]
pub struct RustDocument {
    text: Text,
    editor_lines: Option<Text>,
    lone_cr_breaks: bool,
    nodes: Vec<Node>,
    node_types: NodeTypes,
    isolate_ranges: OnceLock<IsolateRanges>,
    highlights: Vec<HighlightSpan<'static>>,
    configured_highlights: OnceLock<Option<ConfiguredHighlights>>,
    recovered: bool,
    checkpoint: Option<Box<lr::Cache>>,
}

impl RustDocument {
    pub fn parse(text: Text) -> Self {
        Self::parse_editor(text, true)
    }

    pub(crate) fn parse_editor(text: Text, lone_cr_breaks: bool) -> Self {
        Self::parse_with_prefix(text, None, lone_cr_breaks)
    }

    /// Apply byte edits and parse the result. Reuse a validated LR checkpoint
    /// before the first edit when possible. Only strict LR checkpoints can
    /// seed a later parse. Invalid edits leave this document unchanged.
    pub fn reparse(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        let end = changes
            .changes()
            .next()
            .map_or(text.len(), |(range, _)| range.start);
        let prefix = self.checkpoint.as_deref().map(|cache| (cache, end));
        Ok(Self::parse_with_prefix(text, prefix, self.lone_cr_breaks)
            .with_node_types(self.node_types.clone()))
    }

    /// LR reuse in the last parse. The resume offset is in original UTF-8 bytes,
    /// including CRLF. Recovery reports no reuse. Native nodes and highlights
    /// are rebuilt.
    pub fn reuse_stats(&self) -> ReuseStats {
        self.checkpoint
            .as_deref()
            .map_or_else(ReuseStats::default, |cache| cache.reuse)
    }

    pub(crate) fn parse_editor_strict(
        text: Text,
        lone_cr_breaks: bool,
    ) -> Result<Self, ParseError> {
        let parsed = lr::parse(&text, None, true, lone_cr_breaks)?;
        Ok(Self::from_parse(text, parsed, false, lone_cr_breaks))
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
        prefix: Option<(&lr::Cache, usize)>,
        lone_cr_breaks: bool,
    ) -> Self {
        let (parsed, local) = match lr::parse(&text, prefix, false, lone_cr_breaks) {
            Ok(parsed) => (parsed, false),
            Err(_) => (
                lr::Parsed {
                    nodes: recovery::parse(text.as_str()),
                    cache: None,
                    recovered: true,
                },
                true,
            ),
        };
        Self::from_parse(text, parsed, local, lone_cr_breaks)
    }

    fn from_parse(text: Text, parsed: lr::Parsed, local: bool, lone_cr_breaks: bool) -> Self {
        let highlights = highlight::collect(&parsed.nodes, local);
        Self {
            editor_lines: (lone_cr_breaks && !text.has_explicit_lines())
                .then(|| super::line_projection::editor_lines(text.as_str()))
                .flatten(),
            lone_cr_breaks,
            text,
            nodes: parsed.nodes,
            node_types: stock_node_types().clone(),
            isolate_ranges: OnceLock::new(),
            highlights,
            configured_highlights: OnceLock::new(),
            recovered: parsed.recovered,
            checkpoint: parsed.cache.map(Box::new),
        }
    }

    pub(in crate::language) fn from_published_tree(
        text: Text,
        tree: &SyntaxTree,
        lone_cr_breaks: bool,
    ) -> Self {
        Self::from_parse(
            text,
            lr::Parsed {
                nodes: lr::published_nodes(tree),
                cache: None,
                recovered: false,
            },
            false,
            lone_cr_breaks,
        )
        .with_node_types(
            tree.configured_node_types()
                .expect("configured viewport rows")
                .clone(),
        )
    }

    /// Whether the parser used bounded syntax recovery or the local token fallback.
    pub fn is_recovered(&self) -> bool {
        self.recovered
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Logical editor lines in original UTF-8 bytes. With an explicit line
    /// separator, lone CR stays in line content.
    pub fn syntax_lines(&self) -> &Text {
        self.editor_lines.as_ref().unwrap_or(&self.text)
    }

    /// The root includes all document text, including skipped whitespace.
    pub fn root(&self) -> RustNode<'_> {
        RustNode {
            text: &self.text,
            nodes: &self.nodes,
            node_types: &self.node_types,
            id: 0,
        }
    }

    /// All nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = RustNode<'_>> {
        (0..self.nodes.len()).map(|id| RustNode { id, ..self.root() })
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
                let direction = (*node.node_type()?.prop(&ISOLATE)?)?;
                Some((node.range(), direction))
            }))
        });
        ranges.marks(&self.text, self.syntax_lines(), viewport, options)
    }

    fn configured_highlights(&self) -> Option<&ConfiguredHighlights> {
        self.configured_highlights
            .get_or_init(|| {
                (self.node_types.has_different_styles(stock_node_types())
                    && highlight::ordered_tree(&self.nodes, &self.text))
                .then(|| ConfiguredHighlights::build(self.root()))
            })
            .as_ref()
    }

    /// Highlight spans clipped to a byte range. Use the configured rules on
    /// ordered grammar rows. Keep stock highlights for a rowless local fallback
    /// or overlapping recovery nodes. Reject split scalars and split CRLF.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text.slice(range.clone())?;
        if self.text.splits_raw_crlf(range.start) || self.text.splits_raw_crlf(range.end) {
            return None;
        }
        let configured = self.configured_highlights();
        let first = self
            .highlights
            .partition_point(|span| span.range.end <= range.start);
        let end = if range.is_empty() {
            first
        } else {
            self.highlights
                .partition_point(|span| span.range.start < range.end)
        };
        let stock = if configured.is_some() {
            &self.highlights[..0]
        } else {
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

    /// Find a fold that starts on this line and continues past it.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.text.slice(line_start..line_end)?;
        let node = self.path(line_end, Some(Assoc::After)).last()?;
        let mut found = None;
        for node in std::iter::successors(Some(node), |node| node.parent()) {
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

    pub(crate) fn has_configured_indentation(&self) -> bool {
        indent::has_configured_indentation(self)
    }

    /// Compute stock indentation in columns. Return `None` for invalid byte
    /// positions or where the stock rules preserve existing indentation.
    pub fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        indent::indentation(self, position, settings, options)
    }

    pub(in crate::language) fn bracket_node(
        &self,
        position: usize,
        side: Assoc,
    ) -> Option<RustNode<'_>> {
        if !self.text.is_char_boundary(position)
            || super::line_projection::splits_crlf(self.text.as_str(), position)
        {
            return None;
        }
        self.path(position, Some(side)).last()
    }

    fn path(&self, position: usize, side: Option<Assoc>) -> impl Iterator<Item = RustNode<'_>> {
        let mut next = Some(self.root());
        std::iter::from_fn(move || {
            let node = next?;
            let children = &node.data().children;
            let i = children.partition_point(|&id| {
                let end = self.nodes[id].range.end;
                end < position || (end == position && side != Some(Assoc::Before))
            });
            next = children.get(i).and_then(|&id| {
                let range = &self.nodes[id].range;
                (!range.is_empty()
                    && (range.start < position
                        || (side == Some(Assoc::After) && range.start == position)))
                    .then_some(RustNode { id, ..node })
            });
            Some(node)
        })
    }
}
