//! Native XML language services based on `@codemirror/lang-xml` 6.1.0 and
//! `@lezer/xml` 1.0.6. See `docs/licenses/codemirror-lang-xml.txt`.
//!
//! Byte APIs use UTF-8 ranges into the original [`Text`]. [`XmlUnitSyntax`]
//! uses exact UTF-16 units and keeps the original logical lines. The native Lezer
//! runtime parses the published grammar and can reuse deterministic prefixes.
//! Invalid input uses bounded LR recovery, with a local fallback. Recovery can
//! differ from upstream Lezer. The parser does not validate a schema, interpret
//! a DTD, or expand references.

use std::{ops::Range, sync::OnceLock};

use crate::{Assoc, ChangeSet, EditError, EditorState, Text, commands::CommentTokens};

use super::{
    HighlightSpan, IndentContext, IndentOptions, LanguageData, StreamSettings,
    bidi::IsolateRanges,
    lezer::{
        CLOSED_BY, ConfiguredHighlights, LrSyntaxNode, NodeType, NodeTypes, ParseError, ReuseStats,
        StyledNode, SyntaxTree, indent,
    },
    line_projection::editor_lines,
};

mod bidi;
mod brackets;
mod close_tags;
mod completion;
mod highlight;
mod job;
mod lr;

pub use job::{XmlParseJob, XmlParseOutput, XmlParseStep, XmlUnitParseJob};
mod native;
mod parser;
mod quotes;
mod tables;
mod tokens;
mod unit_close_tags;
mod unit_syntax;

pub use bidi::viewport_bidi_isolate_marks;
pub use close_tags::{auto_close_tags, auto_close_tags_in};
pub(crate) use close_tags::{close_tag_at, close_tags_after, html_policy_end_tag_name};
pub use completion::utf16;
pub use completion::{
    XmlAttrSpec, XmlAttribute, XmlCompletion, XmlCompletionResult, XmlCompletionValidity,
    XmlElementSpec, XmlSchema, XmlValue, xml_completion_source,
};
pub(crate) use completion::{published_schema_completion, schema_completion_source};
pub(in crate::language) use lr::PARSER as MOUNT_PARSER;
pub(crate) use lr::{
    parse_mount, parse_raw, parse_raw_utf16, parse_unit_ranges, stock_data_facet, stock_node_types,
};
pub use native::NativeXmlSchemaExtension;
pub use unit_close_tags::{auto_close_tag_input_utf16, auto_close_tags_utf16};
pub(super) use unit_syntax::unit_syntax_field;
pub use unit_syntax::{
    XmlUnitClockScheduler, XmlUnitIdleClock, XmlUnitIdleStep, XmlUnitIdleWork, XmlUnitScheduler,
    XmlUnitSyntax, XmlUnitViewport, XmlUnitViewportError, xml_syntax_utf16,
};
pub(crate) use unit_syntax::{XmlUnitMode, install_xml_utf16};

/// Block comment delimiters from the upstream language data.
pub const BLOCK_COMMENT: (&str, &str) = ("<!--", "-->");

pub(crate) fn language_data() -> LanguageData {
    LanguageData::default()
        .with(
            "commentTokens",
            CommentTokens {
                line: None,
                block: Some(BLOCK_COMMENT),
            },
        )
        .with("indentOnInput", indent_on_input as fn(&str) -> bool)
}

/// Whether the text from a line's start to the cursor triggers reindentation.
pub fn indent_on_input(line_prefix: &str) -> bool {
    trim_js_space(line_prefix) == "</"
}

/// The visible node types of the XML grammar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XmlNodeKind {
    Document,
    Element,
    OpenTag,
    CloseTag,
    SelfClosingTag,
    MismatchedCloseTag,
    MissingCloseTag,
    StartTag,
    StartCloseTag,
    EndTag,
    SelfCloseEndTag,
    TagName,
    Attribute,
    AttributeName,
    AttributeValue,
    Is,
    Text,
    EntityReference,
    CharacterReference,
    Cdata,
    Comment,
    ProcessingInst,
    DoctypeDecl,
    Error,
}

impl XmlNodeKind {
    /// The node's name in the upstream syntax tree.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Document => "Document",
            Self::Element => "Element",
            Self::OpenTag => "OpenTag",
            Self::CloseTag => "CloseTag",
            Self::SelfClosingTag => "SelfClosingTag",
            Self::MismatchedCloseTag => "MismatchedCloseTag",
            Self::MissingCloseTag => "MissingCloseTag",
            Self::StartTag => "StartTag",
            Self::StartCloseTag => "StartCloseTag",
            Self::EndTag => "EndTag",
            Self::SelfCloseEndTag => "SelfCloseEndTag",
            Self::TagName => "TagName",
            Self::Attribute => "Attribute",
            Self::AttributeName => "AttributeName",
            Self::AttributeValue => "AttributeValue",
            Self::Is => "Is",
            Self::Text => "Text",
            Self::EntityReference => "EntityReference",
            Self::CharacterReference => "CharacterReference",
            Self::Cdata => "Cdata",
            Self::Comment => "Comment",
            Self::ProcessingInst => "ProcessingInst",
            Self::DoctypeDecl => "DoctypeDecl",
            Self::Error => "⚠",
        }
    }
}

#[derive(Debug)]
struct Node {
    kind: XmlNodeKind,
    term: Option<u16>,
    range: Range<usize>,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// A borrowed syntax node. A zero-width error or `MissingCloseTag` marks
/// missing syntax without adding bytes to the document.
#[derive(Clone, Copy, Debug)]
pub struct XmlNode<'a> {
    nodes: &'a [Node],
    node_types: &'a NodeTypes,
    id: usize,
}

impl<'a> XmlNode<'a> {
    fn data(self) -> &'a Node {
        &self.nodes[self.id]
    }

    pub(super) fn same_tree(self, other: Self) -> bool {
        std::ptr::eq(self.nodes, other.nodes)
    }

    pub fn kind(self) -> XmlNodeKind {
        self.data().kind
    }

    /// The configured grammar row for this node. Local recovery fallback
    /// nodes do not claim a grammar row, except for the document root.
    pub fn node_type(self) -> Option<&'a NodeType> {
        self.node_types.get(self.data().term?)
    }

    pub fn range(self) -> Range<usize> {
        self.data().range.clone()
    }

    pub fn parent(self) -> Option<Self> {
        self.data().parent.map(|id| Self { id, ..self })
    }

    /// Direct children in source order. Text nodes include whitespace outside tags.
    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.data()
            .children
            .iter()
            .map(move |&id| Self { id, ..self })
    }

    fn child_before(self, pos: usize) -> Option<Self> {
        let children = &self.data().children;
        let before = children.partition_point(|&id| self.nodes[id].range.start < pos);
        let id = *children.get(before.checked_sub(1)?)?;
        Some(Self { id, ..self })
    }

    fn ends_in_error(self) -> bool {
        self.children()
            .next_back()
            .is_some_and(|node| node.kind() == XmlNodeKind::Error)
    }

    /// The tag name used for bracket matching on an open or close tag.
    pub fn bracket_matching_handle(self) -> Option<Self> {
        if !matches!(self.kind(), XmlNodeKind::OpenTag | XmlNodeKind::CloseTag) {
            return None;
        }
        self.children()
            .find(|node| node.kind() == XmlNodeKind::TagName)
    }

    /// The range between an element's opening and closing tags, or between
    /// the opening tag and the end of an unfinished element.
    pub fn fold_range(self) -> Option<Range<usize>> {
        if self.kind() != XmlNodeKind::Element {
            return None;
        }
        let first = self.children().next()?;
        if first.kind() != XmlNodeKind::OpenTag {
            return None;
        }
        let last = self.children().next_back()?;
        let end = if last.kind() == XmlNodeKind::CloseTag {
            last.data().range.start
        } else {
            self.data().range.end
        };
        Some(first.data().range.end..end)
    }
}

impl<'a> StyledNode<'a> for XmlNode<'a> {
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
        self.kind().name()
    }

    fn node_type(self) -> Option<&'a NodeType> {
        self.node_type()
    }
}

/// One XML document and its recovered syntax tree.
#[derive(Debug)]
pub struct XmlDocument {
    text: Text,
    nodes: Vec<Node>,
    node_types: NodeTypes,
    highlights: Vec<HighlightSpan<'static>>,
    configured_highlights: OnceLock<Option<ConfiguredHighlights>>,
    configured_indent: bool,
    strict: Option<Box<lr::Cache>>,
    // None keeps standalone parsing on the original input.
    editor_policy: Option<bool>,
    editor_lines: OnceLock<Option<Text>>,
    isolate_ranges: OnceLock<IsolateRanges>,
}

impl XmlDocument {
    pub fn parse(text: Text) -> Self {
        Self::parse_with_prefix(text, None, None)
    }

    pub(crate) fn parse_editor(text: Text, lone_cr_breaks: bool) -> Self {
        Self::parse_with_prefix(text, None, Some(lone_cr_breaks))
    }

    /// Apply byte edits and parse the new document. Reuse a validated LR
    /// checkpoint before the first edit when possible. Invalid edits leave
    /// this document unchanged. Recovered trees do not keep checkpoints.
    pub fn reparse(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        let end = changes
            .changes()
            .next()
            .map_or(text.len(), |(range, _)| range.start);
        let prefix = self.strict.as_deref().map(|tree| (tree, end));
        Ok(Self::parse_with_prefix(text, prefix, self.editor_policy)
            .with_node_types(self.node_types.clone()))
    }

    /// LR checkpoint reuse in the last parse, in original UTF-8 bytes.
    /// XML node views and highlights are rebuilt, even when LR nodes are reused.
    pub fn reuse_stats(&self) -> ReuseStats {
        self.strict
            .as_deref()
            .map_or_else(ReuseStats::default, |cache| cache.reuse)
    }

    pub(crate) fn parse_editor_strict(
        text: Text,
        lone_cr_breaks: bool,
    ) -> Result<Self, ParseError> {
        let nodes = lr::parse_strict(&text, lone_cr_breaks)?;
        Ok(Self::from_parse(text, nodes, None, Some(lone_cr_breaks)))
    }

    pub(crate) fn uses_lone_cr_breaks(&self) -> bool {
        self.editor_policy.unwrap_or(true)
    }

    pub(crate) fn node_types(&self) -> &NodeTypes {
        &self.node_types
    }

    pub(crate) fn with_node_types(mut self, rows: NodeTypes) -> Self {
        let stock = stock_node_types();
        self.configured_indent = !rows.same_set(stock)
            && (indent::changed_indent_rows(&rows, stock)
                || rows
                    .iter()
                    .zip(stock.iter())
                    .any(|(row, original)| row.prop(&CLOSED_BY) != original.prop(&CLOSED_BY)))
            && self.nodes.iter().all(|node| node.term.is_some());
        self.node_types = rows;
        self.isolate_ranges.take();
        self.configured_highlights.take();
        self
    }

    fn parse_with_prefix(
        text: Text,
        prefix: Option<(&lr::Cache, usize)>,
        editor_policy: Option<bool>,
    ) -> Self {
        let (nodes, strict) = lr::parse(&text, prefix, editor_policy);
        Self::from_parse(text, nodes, strict, editor_policy)
    }

    fn from_parse(
        text: Text,
        nodes: Vec<Node>,
        strict: Option<lr::Cache>,
        editor_policy: Option<bool>,
    ) -> Self {
        let highlights = highlight::collect(&nodes);
        Self {
            text,
            nodes,
            node_types: stock_node_types().clone(),
            highlights,
            configured_highlights: OnceLock::new(),
            configured_indent: false,
            strict: strict.map(Box::new),
            editor_policy,
            editor_lines: OnceLock::new(),
            isolate_ranges: OnceLock::new(),
        }
    }

    pub(crate) fn from_projected_tree(text: Text, tree: &SyntaxTree, lone_cr_breaks: bool) -> Self {
        Self::from_parse(text, lr::published_nodes(tree), None, Some(lone_cr_breaks))
            .with_node_types(
                tree.configured_node_types()
                    .expect("configured viewport rows")
                    .clone(),
            )
    }

    pub(crate) fn editor_lines(&self) -> &Text {
        if !self.uses_lone_cr_breaks() || self.text.has_explicit_lines() {
            return &self.text;
        }
        self.editor_lines
            .get_or_init(|| editor_lines(self.text.as_str()))
            .as_ref()
            .unwrap_or(&self.text)
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The root spans the entire document.
    pub fn root(&self) -> XmlNode<'_> {
        XmlNode {
            nodes: &self.nodes,
            node_types: &self.node_types,
            id: 0,
        }
    }

    /// All nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = XmlNode<'_>> {
        (0..self.nodes.len()).map(|id| XmlNode { id, ..self.root() })
    }

    /// Highlight spans clipped to the supplied range. Return `None` for an
    /// invalid range or byte boundary.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text.slice(range.clone())?;
        let configured = self
            .configured_highlights
            .get_or_init(|| {
                (self.node_types.has_different_styles(stock_node_types())
                    && self.nodes.iter().all(|node| node.term.is_some()))
                .then(|| ConfiguredHighlights::build(self.root()))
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
        let first = self
            .highlights
            .partition_point(|span| span.range.end <= range.start);
        let end = if range.is_empty() {
            first
        } else {
            self.highlights
                .partition_point(|span| span.range.start < range.end)
        };
        self.highlights[first..end]
            .iter()
            .map(move |span| HighlightSpan {
                range: span.range.start.max(range.start)..span.range.end.min(range.end),
                tags: span.tags,
            })
    }

    /// Find a fold that starts on this line and continues past its end.
    /// Prefer an enclosing element only if that element also starts on the line.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.text.slice(line_start..line_end)?;
        let inner = self.path(line_end, Side::Right).last()?;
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

    /// Compute the indentation in columns. A line inside a tag uses the
    /// column of the opening `<` plus one unit. Element content uses the
    /// opening line's indentation plus one unit, except before `</`.
    /// On a verified tree with configured rows, a node without an explicit
    /// indent strategy uses delimiter indentation if its first child has `CLOSED_BY`.
    /// LF, CRLF, and lone CR are line breaks. Positions use original bytes.
    pub fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        self.indentation_with_state(None, position, settings, options)
    }

    pub(crate) fn indentation_with_state(
        &self,
        state: Option<&EditorState>,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        use XmlNodeKind::*;
        let cx = IndentContext::new(self.editor_lines(), position, settings, options)?;
        if self.configured_indent {
            return indent::indentation(LrSyntaxNode::xml(self.root()), state, &cx, Some(0));
        }
        let strict = self.path(position, Side::Strict).last()?;
        let mut inner = strict;
        let mut scan = strict.child_before(position);
        // At a boundary, enter an unfinished node only if its final child
        // marks missing syntax at the node's end.
        while let Some(node) = scan {
            let mut children = node.children();
            let Some(last) = children
                .next_back()
                .filter(|last| last.data().range.end == node.data().range.end)
            else {
                break;
            };
            if last.kind() == Error && last.data().range.is_empty() {
                inner = node;
                scan = children.next_back();
            } else {
                scan = Some(last);
            }
        }
        for node in std::iter::successors(Some(inner), |node| node.parent()) {
            let start = node.data().range.start;
            match node.kind() {
                Element => return element_indentation(&cx, start),
                OpenTag | CloseTag | SelfClosingTag => return tag_indentation(&cx, start),
                _ => {}
            }
        }
        Some(0)
    }

    pub(super) fn bracket_node(&self, position: usize, side: Assoc) -> Option<XmlNode<'_>> {
        if !self.text.is_char_boundary(position)
            || super::line_projection::splits_crlf(self.text.as_str(), position)
        {
            return None;
        }
        self.path(
            position,
            match side {
                Assoc::Before => Side::Left,
                Assoc::After => Side::Right,
            },
        )
        .last()
    }

    fn path(&self, position: usize, side: Side) -> impl Iterator<Item = XmlNode<'_>> {
        let mut next = Some(self.root());
        std::iter::from_fn(move || {
            let node = next?;
            let children = &node.data().children;
            let start = children.partition_point(|&id| {
                let end = self.nodes[id].range.end;
                end < position || (!matches!(side, Side::Left) && end == position)
            });
            next = children[start..].first().and_then(|&id| {
                let start = self.nodes[id].range.start;
                (start < position || (matches!(side, Side::Right) && start == position))
                    .then_some(XmlNode { id, ..node })
            });
            Some(node)
        })
    }
}

#[derive(Clone, Copy)]
enum Side {
    Left,
    Strict,
    Right,
}

fn element_indentation(cx: &IndentContext<'_>, start: usize) -> Option<usize> {
    let line = cx.line_indent(start, Assoc::After)?;
    let after = cx.text_after_pos(cx.position(), Assoc::After)?;
    Some(if trim_js_space(after).starts_with("</") {
        line
    } else {
        line.saturating_add(cx.unit())
    })
}

fn tag_indentation(cx: &IndentContext<'_>, start: usize) -> Option<usize> {
    let column = cx.column(start, Assoc::After)?;
    Some(if column < 0 {
        cx.unit().saturating_sub(column.unsigned_abs())
    } else {
        (column as usize).saturating_add(cx.unit())
    })
}

fn trim_js_space(text: &str) -> &str {
    text.trim_start_matches(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
}
