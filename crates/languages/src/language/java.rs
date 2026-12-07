//! Native Java syntax and editor services from `@codemirror/lang-java` 6.0.2
//! and `@lezer/java` 1.2.1. See `docs/licenses/codemirror-lang-java.txt`.
//!
//! Strict LR parses can reuse a validated prefix checkpoint. GLR and bounded
//! recovery start from scratch, but a recovered document can keep the strict
//! pass's checkpoints for later edits. On invalid input up to 16 KiB, if bounded
//! recovery fails, the fallback can add up to eight closing tokens at EOF or
//! keep a prefix that parses. Recovery can differ from upstream Lezer.
//! Byte APIs use UTF-8 positions and ranges in the original text. Use
//! [`parse_raw_utf16`] or [`JavaLanguage::parse_utf16`](crate::language_data::JavaLanguage::parse_utf16)
//! to parse exact UTF-16 units without projecting line breaks. Legacy
//! [`JavaDocument`] constructors use raw input for syntax and highlights.
//! On documents with lone CR, their editor services use projected lines.
//! The synchronous [`JavaLanguage`](crate::language_data::JavaLanguage)
//! attachment parses normalized editor lines and maps the tree back to bytes.
//! A nonempty explicit line separator keeps lone CR as line content, including
//! when the editor checks the line prefix for indentation after typing.
//! The opt-in viewport attachment also uses this policy for its parse jobs.
//! Use [`java_extension_utf16`] for the stock Java package with timed private
//! parsing and mapped fragments. Only published trees supply editor services.
//! Use [`JavaLanguage::utf16_extension`](crate::language_data::JavaLanguage::utf16_extension)
//! for a synchronous lossless state. It parses content units as stored, with
//! one LF per stored break, and reports UTF-16 positions. Use
//! [`JavaLanguage::viewport_extension_utf16`](crate::language_data::JavaLanguage::viewport_extension_utf16)
//! for manual publication, or
//! [`JavaLanguage::stock_viewport_extension_utf16`](crate::language_data::JavaLanguage::stock_viewport_extension_utf16)
//! to publish bounded prefixes at installation and on edits. Use
//! [`JavaUnitViewport`] or [`JavaUnitClockScheduler`] to extend coverage.

use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

use crate::{
    Assoc, ChangeSet, EditError, EditorState, RangeSet, Text,
    commands::CommentTokens,
    view::{MarkDecoration, Viewport},
};

use super::{
    BidiIsolateOptions, HighlightSpan, IndentOptions, LanguageData, StreamSettings,
    bidi::IsolateRanges,
    lezer::{
        CLOSED_BY, ISOLATE, LrPublication, NodeType, NodeTypes, ParseError, ReuseStats, SyntaxTree,
    },
    line_projection::{NormalizedInput, editor_lines},
};

mod brackets;
mod highlight;
mod indent;
mod job;
mod parser;
mod tables;
mod unit_indent;
mod unit_syntax;

#[cfg(test)]
mod tests;

pub(crate) use brackets::published_quote_syntax;
pub use brackets::{mounted_bracket_gap, viewport_bracket_gap};
pub use job::{JavaParseJob, JavaParseOutput, JavaParseStep, JavaUnitParseJob};
pub use parser::{
    Mode as JavaTop, class_content_parser, parse_raw_utf16, parse_raw_utf16_ranges, parser,
};
pub(crate) use parser::{parse_raw, stock_data_facet, stock_node_types};
pub(super) use unit_syntax::unit_syntax_field;
pub use unit_syntax::{
    JavaUnitClockScheduler, JavaUnitIdleClock, JavaUnitIdleStep, JavaUnitIdleWork, JavaUnitSyntax,
    JavaUnitViewport, JavaUnitViewportError, java_syntax_utf16,
};
pub(crate) use unit_syntax::{JavaUnitMode, install_java_utf16};

/// Install the stock Java language and parse worker in a lossless editor.
/// Creation and edits use the shared monotonic clock. Both the worker and
/// explicit parse requests share one private context per state.
pub fn java_extension_utf16() -> crate::utf16::Extension {
    crate::language_data::java_language().viewport_with_budget(super::lezer::timed::stock_budget())
}

pub const NAME: &str = "java";
pub const LINE_COMMENT: &str = "//";
pub const BLOCK_COMMENT: (&str, &str) = ("/*", "*/");

/// Plan Java isolation marks from the published viewport tree and its
/// configured rows. Return an empty set without a published tree. Marks
/// never extend beyond the published prefix. The host supplies the viewport
/// for this state and applies the marks; this query does not run the parser.
pub fn viewport_bidi_isolate_marks(
    state: &EditorState,
    viewport: &Viewport,
    options: BidiIsolateOptions,
) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
    let Some((doc, output)) = LrPublication::java_document(state) else {
        return Ok(Arc::new(RangeSet::empty()));
    };
    output.covered_bidi_marks(doc.bidi_isolate_marks(viewport, options))
}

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
}

/// Whether the text from the line start to the cursor triggers reindentation.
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

/// A node in the Java document tree. `⚠` marks local recovery.
#[derive(Clone, Copy, Debug)]
pub struct JavaNode<'a> {
    nodes: &'a [Node],
    id: usize,
}

impl<'a> JavaNode<'a> {
    fn data(self) -> &'a Node {
        &self.nodes[self.id]
    }

    /// The term ID in the pinned grammar.
    pub fn term(self) -> u16 {
        self.data().term
    }

    /// The node type name in the pinned grammar.
    pub fn name(self) -> &'static str {
        parser::name(self.term())
    }

    pub fn range(self) -> Range<usize> {
        self.data().range.clone()
    }

    pub fn parent(self) -> Option<Self> {
        self.data().parent.map(|id| Self { id, ..self })
    }

    /// Direct children in source order, including named comments.
    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.data()
            .children
            .iter()
            .map(move |&id| Self { id, ..self })
    }

    /// The pinned grammar group, if this type is in one.
    pub fn group(self) -> Option<&'static str> {
        group(self.term())
    }

    /// Whether the grammar marks the type as skipped.
    pub fn is_skipped(self) -> bool {
        self.term() <= 2
    }

    /// The type of a closing delimiter from the grammar's `closedBy` property.
    pub fn closed_by(self) -> Option<&'static str> {
        closed_by(self.term())
    }

    /// The type of an opening delimiter from the grammar's `openedBy` property.
    pub fn opened_by(self) -> Option<&'static str> {
        opened_by(self.term())
    }

    /// Whether the grammar isolates the node using automatic bidi direction.
    pub fn isolates_direction(self) -> bool {
        isolates_direction(self.term())
    }

    /// The content range for a node with an upstream fold rule.
    pub fn fold_range(self) -> Option<Range<usize>> {
        let range = &self.data().range;
        match fold_rule(self.name())? {
            FoldRule::Comment => Some(range.start + 2..range.end - 2),
            FoldRule::Inside => {
                let mut children = self.children();
                let start = children.next()?.data().range.end;
                let last = children.next_back()?;
                (start < last.data().range.start).then_some(
                    start..if last.term() == 0 {
                        range.end
                    } else {
                        last.data().range.start
                    },
                )
            }
        }
    }
}

fn group(term: u16) -> Option<&'static str> {
    if tables::STATEMENTS.contains(&term) {
        Some("Statement")
    } else if tables::EXPRESSIONS.contains(&term) {
        Some("Expression")
    } else if tables::TYPES.contains(&term) {
        Some("Type")
    } else {
        None
    }
}

fn closed_by(term: u16) -> Option<&'static str> {
    match term {
        11 => Some(")"),
        53 => Some("}"),
        _ => None,
    }
}

fn opened_by(term: u16) -> Option<&'static str> {
    match term {
        10 => Some("("),
        52 => Some("{"),
        _ => None,
    }
}

fn isolates_direction(term: u16) -> bool {
    matches!(term, 1 | 2 | 80 | 81)
}

enum FoldRule {
    Comment,
    Inside,
}

fn fold_rule(name: &str) -> Option<FoldRule> {
    Some(match name {
        "BlockComment" => FoldRule::Comment,
        "Block"
        | "SwitchBlock"
        | "ClassBody"
        | "ElementValueArrayInitializer"
        | "ModuleBody"
        | "EnumBody"
        | "ConstructorBody"
        | "InterfaceBody"
        | "ArrayInitializer" => FoldRule::Inside,
        _ => return None,
    })
}

/// One Java document with a syntax tree and editor services.
#[derive(Debug)]
pub struct JavaDocument {
    text: Text,
    mode: JavaTop,
    lone_cr_breaks: bool,
    editor_lines: Option<Text>,
    editor_nodes: Option<Vec<Node>>,
    isolate_ranges: OnceLock<IsolateRanges>,
    nodes: Vec<Node>,
    node_types: NodeTypes,
    grammar_tree: bool,
    highlights: OnceLock<highlight::Highlights>,
    parse_error: Option<ParseError>,
    incremental: Option<Box<SyntaxTree>>,
    // Attached documents keep normalized checkpoints and report raw offsets.
    editor_reuse: Option<ReuseStats>,
}

impl JavaDocument {
    pub fn parse(text: Text) -> Self {
        Self::parse_with_prefix(text, JavaTop::Program, None)
    }

    /// Parse Java members without an enclosing class. The same editor
    /// services apply, and edits keep the `ClassContent` top rule.
    pub fn parse_class_content(text: Text) -> Self {
        Self::parse_with_prefix(text, JavaTop::ClassContent, None)
    }

    /// Apply byte edits and parse the result. Reuse a validated LR checkpoint
    /// before the first edit when possible. Only strict LR checkpoints can
    /// seed later parses. Invalid edits leave this document unchanged.
    pub fn reparse(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        let end = changes
            .changes()
            .next()
            .map_or(text.len(), |(range, _)| range.start);
        let prefix = self.incremental.as_deref().map(|tree| (tree, end));
        if self.editor_reuse.is_some() {
            return Ok(Self::parse_editor_permissive(
                text,
                self.mode,
                self.node_types.clone(),
                self.lone_cr_breaks,
                prefix,
            ));
        }
        Ok(Self::parse_with_prefix(text, self.mode, prefix))
    }

    /// LR reuse in the last parse. The resume offset is in original UTF-8 bytes.
    /// Native nodes and highlights are rebuilt. Recovered documents report
    /// no reuse, even if they keep a strict checkpoint for a later edit.
    pub fn reuse_stats(&self) -> ReuseStats {
        self.editor_reuse.unwrap_or_else(|| {
            self.incremental
                .as_deref()
                .map_or_else(ReuseStats::default, SyntaxTree::reuse_stats)
        })
    }

    fn parse_with_prefix(text: Text, top: JavaTop, prefix: Option<(&SyntaxTree, usize)>) -> Self {
        let parsed = parser::document_nodes(top, text.as_str(), text.len(), prefix);
        let mut doc = Self::from_parse(text, top, stock_node_types().clone(), parsed, None, true);
        if doc.text.has_explicit_lines() {
            // The legacy constructor keeps its raw editor projection as well.
            doc.editor_lines = editor_lines(doc.text.as_str());
        }
        doc.editor_nodes = doc.editor_lines.as_ref().map(|_| {
            // Lezer's raw line comments stop only at LF. A lone CR can hide
            // following code in the raw tree but not in the editor document.
            let input = NormalizedInput::new(doc.text.as_str());
            let mut parsed = parser::document_nodes(top, &input.text, input.text.len(), None);
            project_nodes(&input, &mut parsed.nodes);
            parsed.nodes
        });
        doc
    }

    pub(crate) fn parse_editor(
        text: Text,
        top: JavaTop,
        strict: bool,
        node_types: NodeTypes,
        lone_cr_breaks: bool,
    ) -> Result<Self, ParseError> {
        if !strict {
            return Ok(Self::parse_editor_permissive(
                text,
                top,
                node_types,
                lone_cr_breaks,
                None,
            ));
        }
        let input = NormalizedInput::for_text(&text, lone_cr_breaks);
        let tree = parse_raw(top, &input.text, true)
            .map_err(|error| error.map_offset(|at| input.original_byte(at)))?;
        let mut parsed = parser::Parsed::from_tree(tree, None, false);
        project_nodes(&input, &mut parsed.nodes);
        Ok(Self::from_parse(
            text,
            top,
            node_types,
            parsed,
            Some(ReuseStats::default()),
            lone_cr_breaks,
        ))
    }

    fn parse_editor_permissive(
        text: Text,
        top: JavaTop,
        node_types: NodeTypes,
        lone_cr_breaks: bool,
        prefix: Option<(&SyntaxTree, usize)>,
    ) -> Self {
        let source = text.as_str();
        let input = NormalizedInput::for_text(&text, lone_cr_breaks);
        let prefix = prefix.map(|(tree, mut end)| {
            // An edit can join or split CRLF at the prefix boundary.
            if end > 0 && source.as_bytes()[end - 1] == b'\r' {
                end -= 1;
            }
            (tree, input.normalized_byte(end))
        });
        let mut parsed = parser::document_nodes(top, &input.text, source.len(), prefix);
        project_nodes(&input, &mut parsed.nodes);
        parsed.parse_error = parsed
            .parse_error
            .map(|error| error.map_offset(|at| input.original_byte(at)));
        let mut reuse = parsed
            .incremental
            .as_ref()
            .map_or_else(ReuseStats::default, SyntaxTree::reuse_stats);
        reuse.resumed_at = input.original_byte(reuse.resumed_at);
        Self::from_parse(text, top, node_types, parsed, Some(reuse), lone_cr_breaks)
    }

    fn from_parse(
        text: Text,
        top: JavaTop,
        node_types: NodeTypes,
        parsed: parser::Parsed,
        editor_reuse: Option<ReuseStats>,
        lone_cr_breaks: bool,
    ) -> Self {
        Self {
            editor_lines: (lone_cr_breaks && !text.has_explicit_lines())
                .then(|| editor_lines(text.as_str()))
                .flatten(),
            text,
            mode: top,
            lone_cr_breaks,
            editor_nodes: None,
            isolate_ranges: OnceLock::new(),
            nodes: parsed.nodes,
            node_types,
            grammar_tree: parsed.grammar_tree,
            highlights: OnceLock::new(),
            parse_error: parsed.parse_error,
            incremental: parsed.incremental.map(Box::new),
            editor_reuse,
        }
    }

    pub(in crate::language) fn from_published_tree(
        text: Text,
        tree: &SyntaxTree,
        lone_cr_breaks: bool,
    ) -> Self {
        let top = if tree.root().term() == JavaTop::ClassContent.term() {
            JavaTop::ClassContent
        } else {
            JavaTop::Program
        };
        Self::from_parse(
            text,
            top,
            tree.configured_node_types()
                .expect("configured viewport rows")
                .clone(),
            parser::Parsed {
                nodes: parser::collect(tree, None),
                parse_error: None,
                incremental: None,
                grammar_tree: true,
            },
            None,
            lone_cr_breaks,
        )
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Logical editor lines. Under the default policy, lone CR maps to LF
    /// at the same byte offset.
    pub fn syntax_lines(&self) -> &Text {
        self.editor_lines.as_ref().unwrap_or(&self.text)
    }

    pub(crate) fn uses_lone_cr_breaks(&self) -> bool {
        self.lone_cr_breaks
    }

    /// The strict parser error, if the document needed local recovery.
    pub fn parse_error(&self) -> Option<ParseError> {
        self.parse_error
    }

    pub fn is_recovered(&self) -> bool {
        self.parse_error.is_some()
    }

    /// The root spans the full document, including skipped whitespace.
    pub fn root(&self) -> JavaNode<'_> {
        JavaNode {
            nodes: &self.nodes,
            id: 0,
        }
    }

    /// Look up a grammar row by term, including configured properties.
    /// The editor can use configured styles and indentation strategies.
    pub fn node_type(&self, term: u16) -> Option<&NodeType> {
        self.node_types.get(term)
    }

    pub(crate) fn node_types(&self) -> &NodeTypes {
        &self.node_types
    }

    /// All visible nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = JavaNode<'_>> {
        (0..self.nodes.len()).map(|id| JavaNode {
            nodes: &self.nodes,
            id,
        })
    }

    /// Highlight spans clipped to an original UTF-8 byte range. Use typed
    /// style rules on verified grammar trees, including bounded recovery.
    /// Local fallback and unordered trees retain stock paint. Return `None`
    /// if the range is reversed or an endpoint is not a UTF-8 boundary.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text.slice(range.clone())?;
        Some(
            self.highlights
                .get_or_init(|| highlight::Highlights::build(self))
                .clipped(range),
        )
    }

    /// Build opt-in bidi marks from the syntax rows' isolate directions.
    /// Stock Java marks comments, strings, and character literals as automatic.
    /// Configured rows can add, change, or disable isolation. The viewport
    /// selects full nodes in original UTF-8 bytes. The host installs and renders
    /// the marks for the same text snapshot.
    pub fn bidi_isolate_marks(
        &self,
        viewport: &Viewport,
        options: BidiIsolateOptions,
    ) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
        let ranges = self.isolate_ranges.get_or_init(|| {
            IsolateRanges::new(self.editor_nodes().iter().filter_map(|node| {
                let direction = self
                    .node_type(node.term)?
                    .prop(&ISOLATE)
                    .copied()
                    .flatten()?;
                let mut range = node.range.clone();
                // Raw line comments can contain the CR of a CRLF break.
                if !range.is_empty()
                    && parser::name(node.term) == "LineComment"
                    && self.text.splits_raw_crlf(range.end)
                {
                    range.end -= 1;
                }
                Some((range, direction))
            }))
        });
        ranges.marks(&self.text, self.syntax_lines(), viewport, options)
    }

    /// Find a fold that starts on the given line and continues past its end.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.text.slice(line_start..line_end)?;
        let mut found = None;
        let inner = self.resolve(line_end, Some(Assoc::After));
        for node in std::iter::successors(Some(inner), |node| node.parent()) {
            if node.data().range.end <= line_end {
                continue;
            }
            if found.is_some() && node.data().range.start < line_start {
                break;
            }
            if let Some(range) = self.fold_node_range(node)
                && (line_start..=line_end).contains(&range.start)
                && line_end < range.end
            {
                found = Some(range);
            }
        }
        found
    }

    pub(super) fn fold_node_range(&self, node: JavaNode<'_>) -> Option<Range<usize>> {
        if node.name() != "BlockComment" {
            return node.fold_range();
        }
        let range = node.range();
        let content = self.text.slice(range.start.checked_add(2)?..range.end)?;
        let mut end = content;
        let mut remaining = 2usize;
        while remaining != 0 {
            if let Some(prefix) = end.strip_suffix("\r\n") {
                end = prefix;
                remaining -= 1;
            } else {
                let ch = end.chars().next_back()?;
                remaining = remaining.checked_sub(ch.len_utf16())?;
                end = &end[..end.len() - ch.len_utf8()];
            }
        }
        Some(range.start + 2..range.start + 2 + end.len())
    }

    /// Compute indentation in columns using the document's line policy.
    /// Return `None` at an invalid byte position or when the upstream rule
    /// preserves the existing indentation.
    pub fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        indent::indentation(self, position, settings, options)
    }

    pub(super) fn service_root(&self) -> Option<super::lezer::LrSyntaxNode<'_>> {
        self.grammar_tree.then(|| {
            super::lezer::LrSyntaxNode::java(
                JavaNode {
                    nodes: self.editor_nodes(),
                    id: 0,
                },
                self,
            )
        })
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
        let stock = stock_node_types();
        if !self.node_types.same_set(stock)
            && let Some(root) = self.service_root()
            && (lr::changed_indent_rows(&self.node_types, stock)
                || self
                    .node_types
                    .iter()
                    .zip(stock.iter())
                    .any(|(row, original)| row.prop(&CLOSED_BY) != original.prop(&CLOSED_BY)))
        {
            return lr::indentation(root, Some(state), lines, Some(0));
        }
        self.indentation(at, lines.settings(), lines.options())
    }

    fn editor_nodes(&self) -> &[Node] {
        self.editor_nodes.as_deref().unwrap_or(&self.nodes)
    }

    fn resolve(&self, position: usize, side: Option<Assoc>) -> JavaNode<'_> {
        let nodes = self.editor_nodes();
        let mut node = JavaNode { nodes, id: 0 };
        loop {
            let children = &node.data().children;
            let index = children.partition_point(|&id| {
                let end = nodes[id].range.end;
                end < position || (end == position && side != Some(Assoc::Before))
            });
            let Some(&id) = children.get(index) else {
                break;
            };
            let range = &nodes[id].range;
            if range.is_empty()
                || range.start > position
                || (range.start == position && side != Some(Assoc::After))
            {
                break;
            }
            node.id = id;
        }
        node
    }
}

fn project_nodes(input: &NormalizedInput<'_>, nodes: &mut [Node]) {
    for node in nodes {
        node.range = input.original_byte(node.range.start)..input.original_byte(node.range.end);
    }
}
