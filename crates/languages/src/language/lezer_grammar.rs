//! Native Lezer grammar services based on `@codemirror/lang-lezer` 6.0.2 and
//! `@lezer/lezer` 1.1.3. See `docs/licenses/codemirror-lang-lezer.txt`.
//!
//! Editor services and [`parse_raw`] use UTF-8 byte ranges. Use
//! [`parse_raw_utf16`] for a direct parse of exact UTF-16 code units.
//! The native LR runtime parses the pinned grammar tables. The stock UTF-16
//! extension stages parsing and reuses verified physical fragments across edits.
//!
//! Differences from upstream:
//!
//! - Use [`parse_raw`] or [`parse_raw_utf16`] for direct parsing. A
//!   [language handle](crate::language_data::lezer_language) configures the
//!   synchronous editor attachment. These are native APIs, not the JavaScript
//!   `LRLanguage` or `LanguageSupport` APIs. They do not compile grammars.
//!   [Stock UTF-16 support](crate::language_data::lezer_extension_utf16) installs
//!   the parse worker. The host supplies idle callbacks.
//! - Strict parsing can resume from a verified prefix, including a prefix
//!   retained after recovery, and replay supported shifted suffix decisions.
//!   The byte document rebuilds its named node and highlight views. A failed
//!   strict pass restarts recovery without its grafts. Direct LR trees expose
//!   buffer membership on named nodes, not a JavaScript `TreeBuffer` object
//!   graph. Bracket and indentation queries use the configured node properties.
//! - Syntax and line queries recognize LF, CRLF, and lone CR by default. A
//!   synchronous attachment with an explicit line separator keeps lone CR as
//!   content. Original text and UTF-8 byte offsets do not change.
//! - Bounded recovery can choose different branches or leave partial output.
//!   A local parser supplies a tree if LR recovery cannot finish within the
//!   allowed work and stack limits.

use super::lezer::FoldRowComparison;
use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

use crate::{
    ChangeSet, EditError, EditorState, RangeSet, Text,
    commands::CommentTokens,
    view::{MarkDecoration, Viewport},
};

use super::{
    BidiIsolateOptions, HighlightSpan, IndentContext, IndentOptions, LanguageData, StreamSettings,
    bidi::IsolateRanges,
    editor_line_policy::EditorLinePolicy,
    fold::fold_on_line,
    lezer::{
        ConfiguredHighlights, ISOLATE, LrPublication, NodeType, NodeTypes, ParseError, ReuseStats,
        StyleTags, StyledNode, SyntaxTree, select_tags,
    },
    lezer::{indent, service_node::LrSyntaxNode},
    line_projection::editor_lines,
};

mod brackets;
mod highlight;
mod job;
mod lexer;
mod lr;
mod parser;
mod tables;

pub(crate) use brackets::published_quote_syntax;
pub use brackets::viewport_bracket_gap;
pub use job::{LezerParseJob, LezerParseOutput, LezerParseStep, LezerUnitParseJob};
pub use lr::{parse_raw, parse_raw_utf16};
pub(crate) use lr::{parse_unit_attachment, parse_unit_ranges, stock_data_facet, stock_node_types};
mod unit_syntax;
pub(super) use unit_syntax::unit_syntax_field;
pub use unit_syntax::{
    LezerUnitClockScheduler, LezerUnitIdleClock, LezerUnitIdleStep, LezerUnitIdleWork,
    LezerUnitScheduler, LezerUnitSyntax, LezerUnitViewport, LezerUnitViewportError,
    lezer_syntax_utf16,
};
pub(crate) use unit_syntax::{LezerUnitMode, install_lezer_utf16};

/// Return configured isolation marks from published viewport syntax.
/// Exclude private stages and nodes outside the publication's coverage.
pub fn viewport_bidi_isolate_marks(
    state: &EditorState,
    viewport: &Viewport,
    options: BidiIsolateOptions,
) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
    let Some((doc, output)) = LrPublication::lezer_document(state) else {
        return Ok(Arc::new(RangeSet::empty()));
    };
    output.covered_bidi_marks(doc.bidi_isolate_marks(viewport, options))
}

/// The upstream language name.
pub const NAME: &str = "lezer";
pub const LINE_COMMENT: &str = "//";
pub const BLOCK_COMMENT: (&str, &str) = ("/*", "*/");

/// The document-wide data provided by the upstream language wrapper.
pub fn language_data() -> LanguageData {
    LanguageData::default()
        .with(
            "commentTokens",
            CommentTokens {
                line: Some(LINE_COMMENT),
                block: Some(BLOCK_COMMENT),
            },
        )
        .with("indentOnInput", indent_on_input as fn(&str) -> bool)
}

/// Whether the text from a line's start to the cursor triggers reindentation.
pub fn indent_on_input(line_prefix: &str) -> bool {
    trim_js_space(line_prefix) == "}"
}

fn trim_js_space(text: &str) -> &str {
    text.trim_start_matches(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
}

macro_rules! node_kinds {
    ($($plain:ident,)*; $($named:ident => $name:literal,)*) => {
        /// The visible node types in the Lezer grammar.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum LezerNodeKind { $($plain,)* $($named,)* }

        impl LezerNodeKind {
            /// The node's name in the upstream syntax tree.
            pub const fn name(self) -> &'static str {
                match self { $(Self::$plain => stringify!($plain),)* $(Self::$named => $name,)* }
            }

            fn from_name(name: &str) -> Self {
                match name {
                    $(stringify!($plain) => Self::$plain,)*
                    $($name => Self::$named,)*
                    _ => unreachable!("unknown node in the pinned Lezer grammar: {name}"),
                }
            }
        }
    };
}

node_kinds! {
    Grammar, LineComment, BlockComment, RuleDeclaration, RuleName, Props, Prop, AtName, Name,
    Literal, PropEsc, ParamList, Body, CharSet, AnyChar, InvertedCharSet, ScopedName, Call, ArgList,
    CharClass, Optional, Repeat, Repeat1, InlineRule, ParenExpression, Specialization, Sequence,
    PrecedenceMarker, PrecedenceName, AmbiguityMarker, Choice, PrecedenceDeclaration,
    PrecedenceBody, Precedence, TokensDeclaration, TokensBody, TokenPrecedenceDeclaration,
    TokenConflictDeclaration, ConflictBody, LiteralTokenDeclaration, LocalTokensDeclaration,
    ElseToken, ExternalTokensDeclaration, Token, ExternalConflictDeclaration,
    ExternalPropDeclaration, ExternalPropSourceDeclaration, ExternalSpecializeDeclaration,
    ContextDeclaration, DialectsDeclaration, DialectBody, TopSkipDeclaration, SkipScope, SkipBody,
    DetectDelimDeclaration,
    ;
    Error => "⚠",
    OpenBrace => "{", CloseBrace => "}", OpenBracket => "[", CloseBracket => "]",
    OpenParen => "(", CloseParen => ")", Equal => "=", Dot => ".", Bar => "|", Bang => "!",
    Tilde => "~", Star => "*", Plus => "+", Question => "?",
    AtSpecialize => "@specialize", AtExtend => "@extend", AtTop => "@top",
    AtPrecedence => "@precedence", AtLeft => "@left", AtRight => "@right", AtCut => "@cut",
    AtTokens => "@tokens", AtConflict => "@conflict", AtLocal => "@local", AtElse => "@else",
    AtExternal => "@external", AtContext => "@context", AtDialects => "@dialects",
    AtSkip => "@skip", AtDetectDelim => "@detectDelim",
    Tokens => "tokens", From => "from", PropKeyword => "prop", As => "as",
    PropSource => "propSource", Extend => "extend", Specialize => "specialize",
}

#[derive(Debug)]
struct Node {
    kind: LezerNodeKind,
    // Some LR node types have the same name but different IDs.
    term: Option<u16>,
    range: Range<usize>,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// A borrowed syntax node. A zero-width error can mark missing syntax.
#[derive(Clone, Copy, Debug)]
pub struct LezerNode<'a> {
    document: &'a LezerDocument,
    id: usize,
}

impl<'a> LezerNode<'a> {
    fn data(self) -> &'a Node {
        &self.document.nodes[self.id]
    }

    pub(super) fn same_tree(self, other: Self) -> bool {
        std::ptr::eq(self.document, other.document)
    }

    pub fn kind(self) -> LezerNodeKind {
        self.data().kind
    }

    /// Return the configured row for this node. Local fallback nodes other
    /// than the root have no verified LR term.
    pub fn node_type(self) -> Option<&'a NodeType> {
        let term = self
            .data()
            .term
            .or_else(|| (self.id == 0).then_some(tables::TOP_TERM))?;
        self.document.node_types().get(term)
    }

    /// Select the first matching rule for a node with a verified grammar row.
    /// Use the document's spans for inherited tags.
    pub fn style_tags(self) -> Option<StyleTags<'a>> {
        let ancestors = std::iter::successors(self.parent(), |node| node.parent())
            .map(|node| node.kind().name());
        select_tags(self.node_type()?, ancestors)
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

    /// Range inside a rule, token, skip, or precedence body.
    pub fn fold_range(self) -> Option<Range<usize>> {
        use LezerNodeKind::*;
        if !matches!(self.kind(), Body | TokensBody | SkipBody | PrecedenceBody) {
            return None;
        }
        let first = self.children().next()?;
        let last = self.children().next_back()?;
        let start = first.data().range.end;
        (start < last.data().range.start).then(|| {
            start..if last.kind() == Error {
                self.data().range.end
            } else {
                last.data().range.start
            }
        })
    }
}

impl<'a> StyledNode<'a> for LezerNode<'a> {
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
        self.node_type()
    }
}

/// One Lezer grammar and its recovered syntax tree.
#[derive(Debug)]
pub struct LezerDocument {
    text: Text,
    editor_lines: Option<Text>,
    bracket_lines: OnceLock<Option<Text>>,
    line_policy: EditorLinePolicy,
    nodes: Vec<Node>,
    highlights: Vec<HighlightSpan<'static>>,
    published: Option<Box<lr::Cache>>,
    node_types: Option<NodeTypes>,
    isolate_ranges: OnceLock<IsolateRanges>,
    configured_highlights: OnceLock<Option<ConfiguredHighlights>>,
    configured_folds: OnceLock<bool>,
}

impl LezerDocument {
    pub fn parse(text: Text) -> Self {
        Self::parse_with_reuse(text, None, EditorLinePolicy::Default)
    }

    /// Apply byte edits and reparse. A valid prefix checkpoint and shifted
    /// suffix decisions can be reused. A verified unchanged gap can supply a
    /// complete body or parenthesized expression. Invalid edits leave this document
    /// unchanged. If recovery is needed, keep only the preceding strict prefix
    /// as a seed for a later strict reparse.
    pub fn reparse(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        if self.fragment_tree_utf16().is_some()
            && let Ok((nodes, cache)) = lr::parse_physical_editor(
                &text,
                self.line_policy,
                false,
                self.published
                    .as_deref()
                    .map(|cache| (cache, &self.text, changes)),
                [false; 2],
            )
        {
            let mut doc = Self::from_nodes(text, nodes, Some(cache), self.line_policy);
            doc.node_types = self.node_types.clone();
            return Ok(doc);
        }
        let reuse = self
            .published
            .as_deref()
            .filter(|cache| !cache.unit_coordinates)
            .map(|cache| (&cache.tree, &self.text, changes));
        let mut document = Self::parse_with_reuse(text, reuse, self.line_policy);
        document.node_types = self.node_types.clone();
        Ok(document)
    }

    /// LR checkpoint reuse in the last parse. The resume offset is in the
    /// original UTF-8 text, including CRLF. Native views are rebuilt.
    pub fn reuse_stats(&self) -> ReuseStats {
        self.published
            .as_deref()
            .map_or_else(ReuseStats::default, |cache| cache.reuse)
    }

    /// The physical fragment tree of an editor attachment. Positions
    /// count UTF-16 units in the parser's line-normalized input, not bytes.
    #[doc(hidden)]
    pub fn fragment_tree_utf16(&self) -> Option<&codemirror_syntax::SyntaxTree> {
        self.published
            .as_deref()
            .filter(|c| c.unit_coordinates)
            .map(|c| c.tree.raw())
    }

    /// Number of whole LR subtrees skipped by the byte checkpoint parser.
    pub fn reused_subtrees(&self) -> usize {
        self.published
            .as_deref()
            .map_or(0, |cache| cache.tree.raw().reused_subtrees())
    }

    /// Count the consuming token decisions reused in the shifted suffix.
    pub fn reused_suffix_actions(&self) -> usize {
        self.published
            .as_deref()
            .map_or(0, |cache| cache.tree.reused_suffix_actions())
    }

    pub(crate) fn parse_editor(
        text: Text,
        strict: bool,
        line_policy: EditorLinePolicy,
    ) -> Result<Self, ParseError> {
        match lr::parse_physical_editor(&text, line_policy, strict, None, [false; 2]) {
            Ok((nodes, cache)) => Ok(Self::from_nodes(text, nodes, Some(cache), line_policy)),
            Err(e) if strict => Err(e),
            Err(_) => Ok(Self::parse_with_reuse(text, None, line_policy)),
        }
    }

    pub(crate) fn remount(&self, strict: bool, changes: &ChangeSet) -> Result<Self, ParseError> {
        let previous = self
            .published
            .as_deref()
            .map(|cache| (cache, &self.text, changes));
        let (nodes, cache) =
            lr::parse_physical_editor(&self.text, self.line_policy, strict, previous, [true; 2])?;
        let mut next = Self::from_nodes(self.text.clone(), nodes, Some(cache), self.line_policy);
        next.node_types = self.node_types.clone();
        Ok(next)
    }

    pub(crate) fn strict_edit(&self, text: Text, changes: &ChangeSet) -> Result<Self, ParseError> {
        let previous = self
            .published
            .as_deref()
            .map(|cache| (cache, &self.text, changes));
        let (nodes, cache) =
            lr::parse_physical_editor(&text, self.line_policy, true, previous, [false; 2])?;
        let mut next = Self::from_nodes(text, nodes, Some(cache), self.line_policy);
        next.node_types = self.node_types.clone();
        Ok(next)
    }

    fn parse_with_reuse(
        text: Text,
        reuse: Option<(&SyntaxTree, &Text, &ChangeSet)>,
        line_policy: EditorLinePolicy,
    ) -> Self {
        let (nodes, published) = lr::parse(&text, reuse, line_policy);
        Self::from_nodes(text, nodes, published, line_policy)
    }

    fn from_nodes(
        text: Text,
        nodes: Vec<Node>,
        published: Option<lr::Cache>,
        line_policy: EditorLinePolicy,
    ) -> Self {
        let highlights = highlight::collect(&nodes);
        Self {
            editor_lines: if line_policy.lone_cr_breaks() && !text.has_explicit_lines() {
                editor_lines(text.as_str())
            } else {
                None
            },
            bracket_lines: OnceLock::new(),
            line_policy,
            text,
            nodes,
            highlights,
            published: published.map(Box::new),
            node_types: None,
            isolate_ranges: OnceLock::new(),
            configured_highlights: OnceLock::new(),
            configured_folds: OnceLock::new(),
        }
    }

    pub(in crate::language) fn from_published_tree(
        text: Text,
        tree: &SyntaxTree,
        line_policy: EditorLinePolicy,
    ) -> Self {
        Self::from_nodes(
            text,
            lr::nodes(tree, std::convert::identity),
            None,
            line_policy,
        )
        .with_node_types(
            tree.configured_node_types()
                .expect("configured viewport rows")
                .clone(),
        )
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

    /// Text for syntax line queries. Project lone CR to LF only under the
    /// default line policy. Use [`Self::text`] for original bytes.
    pub fn syntax_lines(&self) -> &Text {
        self.editor_lines.as_ref().unwrap_or(&self.text)
    }

    pub(crate) fn line_policy(&self) -> EditorLinePolicy {
        self.line_policy
    }

    pub(crate) fn uses_lone_cr_breaks(&self) -> bool {
        self.line_policy.lone_cr_breaks()
    }

    /// The root spans the full document, including skipped whitespace.
    pub fn root(&self) -> LezerNode<'_> {
        LezerNode {
            document: self,
            id: 0,
        }
    }

    /// All nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = LezerNode<'_>> {
        (0..self.nodes.len()).map(|id| LezerNode { id, ..self.root() })
    }

    /// Build bidi isolation marks for nodes with a configured direction. The
    /// stock grammar defines no isolates. Marks have full node ranges in
    /// original bytes. Invalid viewport endpoints return an error.
    pub fn bidi_isolate_marks(
        &self,
        viewport: &Viewport,
        options: BidiIsolateOptions,
    ) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
        let ranges = self.isolate_ranges.get_or_init(|| {
            if self
                .node_types
                .as_ref()
                .is_none_or(|types| types.same_set(stock_node_types()))
            {
                return IsolateRanges::default();
            }
            IsolateRanges::new(self.nodes().filter_map(|node| {
                let direction = (*node.node_type()?.prop(&ISOLATE)?)?;
                Some((node.range(), direction))
            }))
        });
        ranges.marks(&self.text, self.syntax_lines(), viewport, options)
    }

    /// Highlight spans clipped to the supplied byte range. Return `None` if
    /// the range is reversed or either endpoint is invalid.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text.slice(range.clone())?;
        let configured = self
            .configured_highlights
            .get_or_init(|| {
                // The local fallback has no LR term IDs for its children.
                self.root().data().term?;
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

    /// Find a fold that starts within the given line bounds and continues
    /// past them. Keep an inner fold if an ancestor starts before the query.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.text.slice(line_start..line_end)?;
        let inner = self.path(line_end, true).last()?;
        fold_on_line(
            std::iter::successors(Some(inner), |node| node.parent()),
            line_start..line_end,
            LezerNode::range,
            LezerNode::fold_range,
        )
    }

    /// Compute the indentation in columns, using detected braces, brackets,
    /// and parentheses. Return `None` for an invalid UTF-8 byte position.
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
        let lines = IndentContext::new(self.syntax_lines(), position, settings, options)?;
        indent::indentation(LrSyntaxNode::lezer(self.root()), state, &lines, Some(0))
    }

    fn path(&self, position: usize, include_start: bool) -> impl Iterator<Item = LezerNode<'_>> {
        let mut next = Some(self.root());
        std::iter::from_fn(move || {
            let node = next?;
            let children = &node.data().children;
            let i = children.partition_point(|&id| self.nodes[id].range.end <= position);
            next = children.get(i).and_then(|&id| {
                let start = self.nodes[id].range.start;
                (start < position || (include_start && start == position))
                    .then_some(LezerNode { id, ..node })
            });
            Some(node)
        })
    }
}
