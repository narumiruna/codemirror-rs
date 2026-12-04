//! CSS language services from `@codemirror/lang-css` 6.3.1 and `@lezer/css`
//! 1.3.9. See `docs/licenses/codemirror-lang-css.txt`.
//!
//! The native parser uses the published Lezer tables and bounded GLR, with
//! local recovery on errors. A bounded header retry can recover a single
//! missing attribute name or closing bracket before a rule body.
//! Strict LR parses can reuse prefix checkpoints. Recovery is not incremental
//! and can differ from Lezer.
//! [`CssDocument`] uses UTF-8 byte ranges. For raw, unchanged UTF-16 units
//! and unit ranges, use [`parse_raw_utf16`] or [`css_language`].

use std::{ops::Range, sync::OnceLock};

use crate::{ChangeSet, EditError, Text};

use super::{
    HighlightSpan, IndentOptions, StreamSettings, lezer::ReuseStats, line_projection::editor_lines,
};

mod brackets;
pub(super) mod completion;
#[cfg(test)]
mod editor_lines;
mod highlight;
mod indent;
pub(super) mod input;
mod lexer;
mod lr;
mod raw;
mod recovery;
mod tables;
mod tokens;
mod unit_syntax;

pub use completion::utf16;
pub use completion::{
    CssPropertySnapshot, css_completion_source, css_completion_source_with_properties,
    define_css_completion_source, define_css_completion_source_with_properties,
};

pub use lr::{Mode as CssTop, parse_raw_utf16, parse_raw_utf16_ranges};
pub use raw::{CssLanguage, css_language};
pub(crate) use unit_syntax::stock_data as stock_unit_data;
pub(super) use unit_syntax::unit_syntax_field;
pub use unit_syntax::{
    CssUnitClockScheduler, CssUnitIdleClock, CssUnitIdleStep, CssUnitIdleWork, CssUnitSyntax,
    CssUnitViewport, CssUnitViewportError, css_syntax_utf16,
};

/// The name from the upstream language provider.
pub const NAME: &str = "css";
/// The block comment delimiters from the upstream language data.
pub const BLOCK_COMMENT: (&str, &str) = ("/*", "*/");
/// Extra characters that count as part of a word in CSS.
pub const WORD_CHARS: &str = "-";

/// Whether the text from a line's start to the cursor triggers reindentation.
pub fn indent_on_input(line_prefix: &str) -> bool {
    trim_js_space(line_prefix) == "}"
}

fn trim_js_space(text: &str) -> &str {
    text.trim_start_matches(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
}

macro_rules! node_kinds {
    ($($plain:ident,)*; $($named:ident => $name:literal,)*) => {
        /// The visible node types of the CSS grammar.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum CssNodeKind { $($plain,)* $($named,)* }

        impl CssNodeKind {
            /// The name of the node in the upstream syntax tree.
            pub const fn name(self) -> &'static str {
                match self { $(Self::$plain => stringify!($plain),)* $(Self::$named => $name,)* }
            }

            fn from_name(name: &str) -> Self {
                match name {
                    $(stringify!($plain) => Self::$plain,)*
                    $($name => Self::$named,)*
                    _ => unreachable!("unknown node in the pinned CSS grammar: {name}"),
                }
            }
        }
    };
}

node_kinds! {
    Unit, VariableName, QueryCallee, Comment, StyleSheet, RuleSet, UniversalSelector,
    TagSelector, TagName, NamespacedTagSelector, NamespaceName, NestingSelector,
    ClassSelector, ClassName, PseudoClassSelector, PseudoClassName, ArgList, ValueName,
    ParenthesizedValue, AtKeyword, BracketedValue, BracedValue, ColorLiteral, NumberLiteral,
    StringLiteral, BinaryExpression, BinOp, CallExpression, Callee, IfExpression, IfBranch,
    KeywordQuery, FeatureQuery, FeatureName, BinaryQuery, LogicOp, ComparisonQuery, CompareOp,
    UnaryQuery, UnaryQueryOp, ParenthesizedQuery, SelectorQuery, ParenthesizedSelector,
    StyleQuery, ParenthesedQuery, CallQuery, PropertyName, StyleFeature, StyleRange, PseudoQuery,
    CallLiteral, CallTag, ParenthesizedContent, IdSelector, IdName, AttributeSelector,
    AttributeName, NamespacedAttribute, MatchOp, MatchFlag, ChildSelector, ChildOp,
    DescendantSelector, SiblingSelector, SiblingOp, Block, Declaration, Important,
    ImportStatement, Layer, LayerName, MediaStatement, CharsetStatement, NamespaceStatement,
    KeyframesStatement, KeyframeName, KeyframeList, KeyframeSelector, KeyframeRangeName,
    SupportsStatement, ScopeStatement, FontFeatureStatement, FontName, AtRule, Styles,
    ;
    Error => "⚠", Dot => ".", Colon => ":", DoubleColon => "::", Semicolon => ";", Comma => ",",
    CloseParen => ")", OpenParen => "(", CloseBracket => "]", OpenBracket => "[",
    CloseBrace => "}", OpenBrace => "{", Pipe => "|",
    If => "if", Selector => "selector", Style => "style", Import => "import", LayerKeyword => "layer",
    Media => "media", Charset => "charset", Namespace => "namespace", Keyframes => "keyframes",
    Supports => "supports", Scope => "scope", To => "to", FontFeatureValues => "font-feature-values",
}

#[derive(Debug)]
struct Node {
    kind: CssNodeKind,
    term: Option<u16>,
    range: Range<usize>,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// A borrowed CSS syntax node. A zero-width error can mark missing syntax.
#[derive(Clone, Copy, Debug)]
pub struct CssNode<'a> {
    nodes: &'a [Node],
    id: usize,
}

impl<'a> CssNode<'a> {
    fn data(self) -> &'a Node {
        &self.nodes[self.id]
    }

    pub fn kind(self) -> CssNodeKind {
        self.data().kind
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

    /// The range between the braces of a block or keyframe list.
    pub fn fold_range(self) -> Option<Range<usize>> {
        use CssNodeKind::*;
        if !matches!(self.kind(), Block | KeyframeList) {
            return None;
        }
        let first = self.children().next()?;
        let last = self.children().next_back()?;
        let from = first.data().range.end;
        let to = last.data().range.start;
        (from < to).then(|| {
            from..if last.kind() == Error {
                self.data().range.end
            } else {
                to
            }
        })
    }
}

/// One CSS stylesheet or declaration list and its syntax tree.
///
/// A bounded retry can preserve a single missing binary right operand as a
/// zero-width error before `)` or `,`, or at the end of a declaration. The
/// retry keeps the real delimiters and does not parse the next declaration.
#[derive(Debug)]
pub struct CssDocument {
    text: Text,
    nodes: Vec<Node>,
    // Standalone parsing and indentation keep lone CR. Standalone bracket
    // scans use the default logical line policy for raw text.
    lone_cr_breaks: Option<bool>,
    projected_lines: OnceLock<Option<Text>>,
    highlights: Vec<HighlightSpan<'static>>,
    mode: lr::Mode,
    strict: Option<Box<lr::Strict>>,
}

impl CssDocument {
    /// Parse a standalone stylesheet, keeping lone CR in the parser input.
    pub fn parse(text: Text) -> Self {
        Self::parse_with_prefix(text, lr::Mode::Sheet, None, None)
    }

    /// Parse a CSS declaration list, such as an HTML `style` attribute.
    pub fn parse_styles(text: Text) -> Self {
        Self::parse_with_prefix(text, lr::Mode::Styles, None, None)
    }

    pub(crate) fn parse_in_editor(text: Text, lone_cr_breaks: bool) -> Self {
        Self::parse_with_prefix(text, lr::Mode::Sheet, Some(lone_cr_breaks), None)
    }

    pub(crate) fn uses_lone_cr_breaks(&self) -> Option<bool> {
        self.lone_cr_breaks
    }

    /// Apply UTF-8 byte edits and parse with the same start rule. Invalid edits
    /// leave this document unchanged. Only strict LR prefixes can be reused.
    pub fn reparse(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        let end = changes
            .changes()
            .next()
            .map_or(text.len(), |(range, _)| range.start);
        let prefix = self.strict.as_deref().map(|strict| (strict, end));
        Ok(Self::parse_with_prefix(
            text,
            self.mode,
            self.lone_cr_breaks,
            prefix,
        ))
    }

    /// Report LR checkpoint reuse, not reuse of the flattened editor tree.
    /// The resume offset is in logical input bytes (a normalized CRLF counts as one byte).
    /// GLR, recovery, and a new color specialization table report no reuse.
    pub fn reuse_stats(&self) -> ReuseStats {
        self.strict
            .as_deref()
            .map_or_else(ReuseStats::default, lr::Strict::reuse_stats)
    }

    fn parse_with_prefix(
        text: Text,
        mode: lr::Mode,
        lone_cr_breaks: Option<bool>,
        prefix: Option<(&lr::Strict, usize)>,
    ) -> Self {
        let stored_lines = lone_cr_breaks.is_some() && text.has_explicit_lines();
        let lines = if lone_cr_breaks == Some(true) {
            project_raw_lines(&text)
        } else {
            None
        };
        let source = lines.as_ref().unwrap_or(&text).as_str();
        let input = if stored_lines {
            input::Input::for_editor_lines(&text)
        } else {
            input::Input::new(source, false)
        };
        let (nodes, strict) = lr::parse_incremental(&input, mode, prefix).unwrap_or_else(|error| {
            let split_string = if stored_lines || lines.is_some() {
                recovery::split_string(
                    text.as_str(),
                    lines.as_ref().map(Text::as_str),
                    &input,
                    mode,
                    error,
                )
            } else {
                None
            };
            // Local recovery still uses byte slices and its existing fragment rules.
            let nodes = split_string.unwrap_or_else(|| match mode {
                lr::Mode::Sheet => recovery::parse(source),
                lr::Mode::Styles => recovery::parse_inline(source),
            });
            (nodes, None)
        });
        let highlights = highlight::collect(&nodes);
        Self {
            text,
            nodes,
            lone_cr_breaks,
            projected_lines: if lone_cr_breaks.is_some() {
                OnceLock::from(lines)
            } else {
                OnceLock::new()
            },
            highlights,
            mode,
            strict: strict.map(Box::new),
        }
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    // Use stored line geometry when available. Project lone CR only when
    // the editor or a standalone bracket scan uses the default line policy.
    fn syntax_lines(&self) -> &Text {
        self.projected_lines
            .get_or_init(|| project_raw_lines(&self.text))
            .as_ref()
            .unwrap_or(&self.text)
    }

    /// The root spans the full document, including skipped whitespace.
    pub fn root(&self) -> CssNode<'_> {
        CssNode {
            nodes: &self.nodes,
            id: 0,
        }
    }

    /// All nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = CssNode<'_>> {
        (0..self.nodes.len()).map(|id| CssNode { id, ..self.root() })
    }

    /// Highlight spans clipped to the requested byte range. Return `None`
    /// when the range is reversed or an endpoint is invalid.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text.slice(range.clone())?;
        let start = self
            .highlights
            .partition_point(|span| span.range.end <= range.start);
        let end = if range.is_empty() {
            start
        } else {
            self.highlights
                .partition_point(|span| span.range.start < range.end)
        };
        Some(
            self.highlights[start..end]
                .iter()
                .map(move |span| HighlightSpan {
                    range: span.range.start.max(range.start)..span.range.end.min(range.end),
                    tags: span.tags,
                }),
        )
    }

    /// Find the outermost fold that starts on this line and continues past it.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.text.slice(line_start..line_end)?;
        self.path(line_end, true)
            .filter_map(CssNode::fold_range)
            .find(|range| (line_start..=line_end).contains(&range.start) && line_end < range.end)
    }

    /// Compute the indentation in columns. Return `None` when the position
    /// is not a valid byte boundary.
    pub fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        indent::indentation(self, position, settings, options)
    }

    pub(in crate::language) fn indentation_in_markdown(
        &self,
        map: super::markdown::MarkdownSourceMap<'_>,
        lines: &super::IndentContext<'_>,
    ) -> Option<usize> {
        indent::with_context(
            self,
            super::stylesheet_indent::StylesheetIndent::mounted(lines, map),
            None,
        )
    }

    fn path(&self, position: usize, include_start: bool) -> impl Iterator<Item = CssNode<'_>> {
        let mut next = Some(self.root());
        std::iter::from_fn(move || {
            let node = next?;
            let children = &node.data().children;
            let i = children.partition_point(|&id| self.nodes[id].range.end <= position);
            next = children.get(i).and_then(|&id| {
                let start = self.nodes[id].range.start;
                (start < position || (include_start && start == position))
                    .then_some(CssNode { id, ..node })
            });
            Some(node)
        })
    }
}

fn project_raw_lines(text: &Text) -> Option<Text> {
    if text.has_explicit_lines() {
        None
    } else {
        editor_lines(text.as_str())
    }
}
