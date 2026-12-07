//! Native Go language services based on `@codemirror/lang-go` 6.0.1 and
//! `@lezer/go` 1.0.1. See `docs/licenses/codemirror-lang-go.txt`.
//!
//! The parser uses published tables, bounded GLR, and a shift context on
//! each branch to insert semicolons. Go GLR keeps up to 12 branches after
//! a normal round and checks a hard cap of 48 during splits. All branches
//! share a budget of 768 work units per input byte or raw UTF-16 unit plus
//! a fixed grammar allowance. Stack limits still apply. Deterministic LR parses can reuse an
//! unchanged prefix, including after bounded recovery. GLR and local repairs
//! run from scratch. When bounded recovery fails, a single missing selector
//! field in a call can keep the full editor tree. If that repair does not
//! apply, a fallback keeps a parseable prefix and marks the unparsed suffix.
//! Ranges use UTF-8 bytes except in the UTF-16 APIs. The lossless editor
//! attachment exposes syntax, metadata, folds, and indentation from its
//! synchronous parse or from a caller-driven viewport publication.
//! Completion includes fixed snippets, keywords, and syntax-scoped local names.
//! Use [`utf16::go_extension`] to opt into these sources in a lossless state.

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
    BidiIsolateOptions, HighlightSpan, IndentContext, IndentOptions, LanguageData, StreamSettings,
    bidi::IsolateRanges,
    lezer::{
        ConfiguredHighlights, ISOLATE, LrPublication, LrSyntaxNode, NodeType, NodeTypes,
        ParseError, ReuseStats, StyledNode,
    },
    line_projection::splits_crlf,
};

mod brackets;
mod byte_input;
pub(in crate::language) use byte_input::ByteInput;
mod completion;
mod highlight;
mod indent;
mod job;
mod kind;
mod parser;
mod tables;
mod tokens;
mod unit_indent;
mod unit_syntax;

pub(crate) use brackets::published_quote_syntax;
pub use completion::utf16;
pub use completion::{
    GoSnippet, SNIPPETS, go_completion_snippet, go_local_completion, go_snippet_completion,
};
pub use job::{GoParseJob, GoParseOutput, GoParseStep, GoUnitParseJob};
pub use kind::GoNodeKind;
pub(crate) use parser::{
    parse_raw, parse_raw_utf16, parse_raw_utf16_ranges, stock_data_facet, stock_node_types,
};
pub(super) use unit_syntax::unit_syntax_field;
pub use unit_syntax::{
    GoUnitClockScheduler, GoUnitIdleClock, GoUnitIdleStep, GoUnitIdleWork, GoUnitScheduler,
    GoUnitSyntax, GoUnitViewport, GoUnitViewportError, go_syntax_utf16,
};
pub(crate) use unit_syntax::{GoUnitMode, install_go_utf16};

/// Plan Go isolation marks from published viewport syntax. Configured rows
/// apply, but a private stage or uncovered node cannot supply a mark.
/// The host supplies the visible ranges and paints the result.
pub fn viewport_bidi_isolate_marks(
    state: &EditorState,
    viewport: &Viewport,
    options: BidiIsolateOptions,
) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
    let Some((doc, output)) = LrPublication::go_document(state) else {
        return Ok(Arc::new(RangeSet::empty()));
    };
    output.covered_bidi_marks(doc.bidi_isolate_marks(viewport, options))
}

/// The upstream language name.
pub const NAME: &str = "go";
pub const LINE_COMMENT: &str = "//";
pub const BLOCK_COMMENT: (&str, &str) = ("/*", "*/");
pub const CLOSE_BRACKETS: [char; 6] = ['(', '[', '{', '\'', '"', '`'];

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
                brackets: Some(&["(", "[", "{", "'", "\"", "`"]),
                ..Default::default()
            },
        )
}

/// Whether the line from its start to the cursor triggers reindentation.
pub fn indent_on_input(line_prefix: &str) -> bool {
    matches!(trim_js_space(line_prefix), "case" | "default" | "}")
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

/// A borrowed Go syntax node. An empty error node can mark missing syntax.
#[derive(Clone, Copy, Debug)]
pub struct GoNode<'a> {
    nodes: &'a [Node],
    node_types: Option<&'a NodeTypes>,
    source: &'a str,
    id: usize,
}

impl<'a> GoNode<'a> {
    fn data(self) -> &'a Node {
        &self.nodes[self.id]
    }

    pub fn kind(self) -> GoNodeKind {
        GoNodeKind::from_term(self.term())
    }

    /// The grammar-local term ID, including distinct IDs for repeated names.
    pub fn term(self) -> u16 {
        self.data().term
    }

    /// The immutable type row for this term.
    pub fn node_type(self) -> &'a NodeType {
        self.node_types
            .unwrap_or_else(|| stock_node_types())
            .get(self.term())
            .expect("valid Go node term")
    }

    pub fn range(self) -> Range<usize> {
        self.data().range.clone()
    }

    pub(super) fn same_tree(self, other: Self) -> bool {
        std::ptr::eq(self.nodes, other.nodes)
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

    /// The fold range for a node with an upstream fold rule.
    pub fn fold_range(self) -> Option<Range<usize>> {
        use GoNodeKind::*;
        let range = &self.data().range;
        if self.kind() == BlockComment {
            let comment = &self.source[range.clone()];
            // The property subtracts two UTF-16 units, even for an unfinished
            // comment. Keep the result on a valid byte boundary.
            let mut before_end = comment;
            let mut units = 2usize;
            while units != 0 {
                if let Some(prefix) = before_end.strip_suffix("\r\n") {
                    before_end = prefix;
                    units -= 1;
                } else {
                    let last = before_end.chars().next_back()?;
                    before_end = &before_end[..before_end.len() - last.len_utf8()];
                    units = units.checked_sub(last.len_utf16())?;
                }
            }
            return (before_end.len() >= 2)
                .then(|| range.start + 2..range.start + before_end.len());
        }
        if !has_inside_fold(self.kind().name()) {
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

fn has_inside_fold(name: &str) -> bool {
    matches!(
        name,
        "Block"
            | "SwitchBlock"
            | "SelectBlock"
            | "LiteralValue"
            | "InterfaceType"
            | "StructType"
            | "SpecList"
    )
}

impl<'a> StyledNode<'a> for GoNode<'a> {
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
        self.node_type().name()
    }

    fn node_type(self) -> Option<&'a NodeType> {
        Some(self.node_type())
    }
}

/// One Go document and its native syntax tree.
#[derive(Debug)]
pub struct GoDocument {
    text: Text,
    nodes: Vec<Node>,
    highlights: Vec<HighlightSpan<'static>>,
    configured_highlights: OnceLock<Option<ConfiguredHighlights>>,
    isolate_ranges: OnceLock<IsolateRanges>,
    recovered: bool,
    verified: bool,
    ordered: OnceLock<bool>,
    cache: Option<Box<parser::Cache>>,
    bodies: Option<Box<byte_input::ByteCache>>,
    editor_lines: Option<Text>,
    lone_cr_breaks: bool,
    // Standalone and mounted parses keep their existing data routing.
    node_types: Option<NodeTypes>,
}

impl GoDocument {
    pub fn parse(text: Text) -> Self {
        Self::parse_editor(text, true)
    }

    pub(crate) fn parse_editor(text: Text, lone_cr_breaks: bool) -> Self {
        Self::parse_with_prefix(text, None, lone_cr_breaks, None)
    }

    pub(crate) fn parse_editor_strict(
        text: Text,
        lone_cr_breaks: bool,
    ) -> Result<Self, ParseError> {
        Self::strict_revision(text, lone_cr_breaks, None)
    }

    pub(crate) fn strict_edit(&self, text: Text, changes: &ChangeSet) -> Result<Self, ParseError> {
        let desc = changes.desc(self.text.len()).expect("validated byte edit");
        Self::strict_revision(
            text,
            self.lone_cr_breaks,
            self.bodies.as_deref().map(|c| (c, &desc)),
        )
    }

    fn strict_revision(
        text: Text,
        lone_cr_breaks: bool,
        previous: Option<(&byte_input::ByteCache, &crate::ChangeDesc)>,
    ) -> Result<Self, ParseError> {
        if let Some(result) = byte_input::attached(&text, lone_cr_breaks, true, previous) {
            let (parsed, cache) = result?;
            let mut doc = Self::from_parse(text, parsed, lone_cr_breaks);
            doc.bodies = Some(Box::new(cache));
            return Ok(doc);
        }
        let nodes = parser::parse_editor_strict(&text, lone_cr_breaks)?;
        Ok(Self::from_parse(
            text,
            parser::Parsed {
                nodes,
                recovered: false,
                verified: true,
                cache: None,
            },
            lone_cr_breaks,
        ))
    }

    pub(crate) fn with_node_types(mut self, node_types: NodeTypes) -> Self {
        self.node_types = Some(node_types);
        self.configured_highlights.take();
        self.isolate_ranges.take();
        self
    }

    pub(crate) fn uses_lone_cr_breaks(&self) -> bool {
        self.lone_cr_breaks
    }

    pub(crate) fn configured_node_types(&self) -> Option<&NodeTypes> {
        self.node_types.as_ref()
    }

    /// Apply byte edits and parse the new document. Reuse a validated LR
    /// checkpoint before the first edit when possible. Invalid edits leave
    /// this document unchanged. Recovery can retain checked strict prefix
    /// checkpoints for a later repair; it does not reuse recovered nodes.
    pub fn reparse(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        let end = changes
            .changes()
            .next()
            .map_or(text.len(), |(range, _)| range.start);
        let prefix = self.cache.as_deref().map(|cache| (cache, end));
        let desc = changes.desc(self.text.len())?;
        let mut next = Self::parse_with_prefix(
            text,
            prefix,
            self.lone_cr_breaks,
            self.bodies.as_deref().map(|c| (c, &desc)),
        );
        next.node_types = self.node_types.clone();
        Ok(next)
    }

    /// LR checkpoint reuse in the last parse. The resume offset is in the
    /// original UTF-8 text, including CRLF. GLR and recovered trees report
    /// zero reuse. Native nodes and highlights are rebuilt.
    pub fn reuse_stats(&self) -> ReuseStats {
        self.cache
            .as_deref()
            .map_or_else(ReuseStats::default, |cache| cache.reuse)
    }

    fn parse_with_prefix(
        text: Text,
        prefix: Option<(&parser::Cache, usize)>,
        lone_cr_breaks: bool,
        previous: Option<(&byte_input::ByteCache, &crate::ChangeDesc)>,
    ) -> Self {
        // Keep the byte parser's verified checkpoints when it has them. Use
        // physical fragments for other large files, including anonymous repeats.
        // Neither the presence of braces nor the size of a named block proves reuse.
        let initial = previous
            .is_none()
            .then(|| parser::parse(&text, prefix, lone_cr_breaks));
        if initial.as_ref().is_none_or(|p| p.cache.is_none())
            && let Some(Ok((parsed, cache))) =
                byte_input::attached(&text, lone_cr_breaks, false, previous)
        {
            let mut doc = Self::from_parse(text, parsed, lone_cr_breaks);
            doc.bodies = Some(Box::new(cache));
            return doc;
        }
        let parsed = initial.unwrap_or_else(|| parser::parse(&text, prefix, lone_cr_breaks));
        Self::from_parse(text, parsed, lone_cr_breaks)
    }

    fn from_parse(text: Text, parsed: parser::Parsed, lone_cr_breaks: bool) -> Self {
        let highlights = highlight::collect(GoNode {
            nodes: &parsed.nodes,
            node_types: None,
            source: text.as_str(),
            id: 0,
        });
        Self {
            editor_lines: (lone_cr_breaks && !text.has_explicit_lines())
                .then(|| super::line_projection::editor_lines(text.as_str()))
                .flatten(),
            lone_cr_breaks,
            text,
            nodes: parsed.nodes,
            highlights,
            configured_highlights: OnceLock::new(),
            isolate_ranges: OnceLock::new(),
            recovered: parsed.recovered,
            verified: parsed.verified,
            ordered: OnceLock::new(),
            cache: parsed.cache.map(Box::new),
            bodies: None,
            node_types: None,
        }
    }

    pub(in crate::language) fn from_published_tree(
        text: Text,
        tree: &super::lezer::SyntaxTree,
        lone_cr_breaks: bool,
    ) -> Self {
        let nodes = parser::published_nodes(tree);
        let recovered = nodes.iter().any(|n| n.term == 0);
        Self::from_parse(
            text,
            parser::Parsed {
                nodes,
                recovered,
                verified: true,
                cache: None,
            },
            lone_cr_breaks,
        )
        .with_node_types(
            tree.configured_node_types()
                .expect("configured viewport rows")
                .clone(),
        )
    }

    /// Whether the native LR and GLR parser needed recovery.
    pub fn is_recovered(&self) -> bool {
        self.recovered
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Logical editor lines in original bytes. Only raw text with the default
    /// policy maps lone CR to LF at the same byte offset.
    pub fn syntax_lines(&self) -> &Text {
        self.editor_lines.as_ref().unwrap_or(&self.text)
    }

    /// The root covers the full document, including skipped whitespace.
    pub fn root(&self) -> GoNode<'_> {
        GoNode {
            nodes: &self.nodes,
            node_types: self.node_types.as_ref(),
            source: self.text.as_str(),
            id: 0,
        }
    }

    /// All nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = GoNode<'_>> {
        (0..self.nodes.len()).map(|id| GoNode { id, ..self.root() })
    }

    /// Collect bidi isolation marks on verified Go nodes in the viewport.
    /// The configured `ISOLATE` property controls direction and removal.
    /// The host installs and draws these marks in the original byte ranges.
    pub fn bidi_isolate_marks(
        &self,
        viewport: &Viewport,
        options: BidiIsolateOptions,
    ) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
        let ranges = self.isolate_ranges.get_or_init(|| {
            IsolateRanges::new(self.nodes().filter_map(|node| {
                let rows = if self.verified {
                    node.node_type()
                } else {
                    stock_node_types().get(node.term())?
                };
                let direction = (*rows.prop(&ISOLATE)?)?;
                Some((node.range(), direction))
            }))
        });
        ranges.marks(&self.text, self.syntax_lines(), viewport, options)
    }

    fn verified_layout(&self) -> bool {
        self.verified
            && *self.ordered.get_or_init(|| {
                self.nodes.iter().all(|node| {
                    let mut end = node.range.start;
                    node.children.iter().all(|&id| {
                        let range = &self.nodes[id].range;
                        let valid = end <= range.start && range.end <= node.range.end;
                        end = range.end;
                        valid
                    })
                })
            })
    }

    pub(super) fn service_root(&self) -> Option<LrSyntaxNode<'_>> {
        self.verified_layout()
            .then(|| LrSyntaxNode::go(self.root()))
    }

    fn configured_highlights(&self) -> Option<&ConfiguredHighlights> {
        self.configured_highlights
            .get_or_init(|| {
                (self
                    .node_types
                    .as_ref()?
                    .has_different_styles(stock_node_types())
                    && self.verified_layout())
                .then(|| ConfiguredHighlights::build(self.root()))
            })
            .as_ref()
    }

    /// Highlight spans clipped to a UTF-8 byte range. Use configured rows on
    /// verified ordered trees. Keep stock paint during syntax fallback.
    /// Return `None` for an invalid endpoint, reversed range, or split CRLF.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text.slice(range.clone())?;
        if splits_crlf(self.text.as_str(), range.start)
            || splits_crlf(self.text.as_str(), range.end)
        {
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

    /// Find a fold that starts on this line and continues past its end.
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

    /// Compute the indentation in columns. Return `None` for invalid byte
    /// positions or where upstream preserves the current indentation.
    pub fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        indent::indentation(self, position, settings, options, stock_node_types())
    }

    pub(super) fn indentation_in_state(
        &self,
        state: &EditorState,
        context: &IndentContext<'_>,
    ) -> Option<usize> {
        let at = context.position();
        if self.text.splits_raw_crlf(at) {
            return None;
        }
        let stock = stock_node_types();
        let configured = self
            .node_types
            .as_ref()
            .filter(|rows| !rows.same_set(stock) && self.verified_layout());
        if configured.is_some_and(|rows| super::lezer::indent::changed_indent_rows(rows, stock)) {
            return super::lezer::indent::indentation(
                LrSyntaxNode::go(self.root()),
                Some(state),
                context,
                Some(0),
            );
        }
        // Default indentation also reads configured closing names. Keep the
        // Go resolver for this case, including its missing-opener alignment.
        indent::indentation(
            self,
            at,
            context.settings(),
            context.options(),
            configured.unwrap_or(stock),
        )
    }

    /// Candidate indentation gap between adjacent matching syntax tokens.
    /// The newline command still checks that the gap is whitespace on one line.
    pub fn bracket_gap_for_indent(&self, position: usize) -> Option<Range<usize>> {
        use GoNodeKind::*;
        if !self.text.is_char_boundary(position) {
            return None;
        }
        let node = self.path(position, None).last()?;
        let open = node
            .children()
            .rev()
            .find(|child| child.range().start < position)?;
        let close = node
            .children()
            .find(|child| child.range().start >= position)?;
        (open.range().end <= position
            && matches!(
                (open.kind(), close.kind()),
                (OpenBrace, CloseBrace) | (OpenBracket, CloseBracket) | (OpenParen, CloseParen)
            ))
        .then(|| open.range().end..close.range().start)
    }

    fn path(&self, position: usize, side: Option<Assoc>) -> impl Iterator<Item = GoNode<'_>> {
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
                    .then_some(GoNode { id, ..node })
            });
            Some(node)
        })
    }
}
