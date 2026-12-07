//! SQL language services from `@codemirror/lang-sql` 6.10.0 and its bundled
//! Lezer grammar. See `docs/licenses/codemirror-lang-sql.txt`.
//!
//! The parser uses the published grammar tables and a native dialect tokenizer.
//! It can reuse a verified strict LR prefix after an edit. On malformed input
//! it uses the dialect grammar's recovery tree, including errors inside
//! qualified names and groups. If recovery fails, a linear scanner supplies the tree.
//! Byte documents use original UTF-8 ranges. A fold with an endpoint
//! inside a surrogate pair is not representable as a byte range. For exact UTF-16
//! input with LF-only line comments, use [`SqlLanguage::parse_raw_utf16`].
//! The module supplies keyword and schema completion sources, an opt-in native
//! schema registration, and optional bidirectional isolation marks. Exact-unit
//! parsers and attachments can override typed node properties.

use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

use codemirror_syntax::sql::SqlFragments;

use crate::{Assoc, ChangeSet, EditError, EditorSelection, SelectionRange, Text};

use super::{
    HighlightSpan, IndentContext, IndentOptions, StreamSettings,
    lezer::{GrammarSpec, ParseError, Parser, ReuseStats, SyntaxNode, SyntaxTree, Tokenizer},
    line_projection::NormalizedInput,
};

mod bidi;
mod completion;
mod dialect;
mod highlight;
mod parser_config;
pub use parser_config::{SqlContextTracker, SqlTokenizer};
mod recovery;
mod tables;
mod tokenizer;
mod unit_syntax;

pub(crate) use unit_syntax::stock_data as stock_unit_data;
pub use unit_syntax::{
    SqlDonorSelection, SqlIdleClock, SqlParseWorker, SqlParserConfig, SqlRangeParseOutput,
    SqlUnitParseJob, SqlUnitParseOutput, SqlUnitSyntax, sql_parse_clock_utf16,
    sql_parse_worker_utf16, sql_syntax_utf16,
};
pub(super) use unit_syntax::{SqlOwnedJob, unit_syntax_field};

pub use bidi::{SqlBidiIsolate, SqlBidiIsolateOptions};
pub use completion::{
    NativeSqlSchemaExtension, SqlKeywordCompletionSource, SqlNamespace, SqlSchemaCompletionSource,
    SqlSchemaConfig, SqlSchemaOption, SqlUnitSchemaConfig, keyword_completion_source,
    keyword_completion_source_units_with, keyword_completion_source_utf16,
    keyword_completion_source_with_utf16, keyword_completion_support_utf16,
    schema_completion_source, schema_completion_source_items_utf16, schema_completion_source_utf16,
    schema_completion_support_utf16, try_keyword_completion_source_with_utf16,
    try_schema_completion_source,
};
pub use dialect::{SqlDialect, SqlDialectSpec, SqlUnitDialectSpec, SqlWord};

/// The language name and default language data shared by all dialects.
pub const NAME: &str = "sql";
pub const LINE_COMMENT: &str = "--";
pub const BLOCK_COMMENT: (&str, &str) = ("/*", "*/");
pub const CLOSE_BRACKETS: [char; 6] = ['(', '[', '{', '\'', '"', '`'];

macro_rules! node_kinds {
    ($($kind:ident => $name:literal),+ $(,)?) => {
        /// The visible node types of the bundled grammar.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum SqlNodeKind { $($kind),+ }

        impl SqlNodeKind {
            pub const fn name(self) -> &'static str {
                match self { $(Self::$kind => $name),+ }
            }

            fn from_term(term: u16) -> Self {
                match term {
                    31 => Self::Statement, // the optional final statement
                    $(x if x == Self::$kind as u16 => Self::$kind,)+
                    _ => unreachable!("unknown SQL grammar term {term}"),
                }
            }
        }
    };
}

// The order up to Brackets matches the grammar term IDs.
node_kinds! {
    Error => "⚠", LineComment => "LineComment", BlockComment => "BlockComment",
    String => "String", Number => "Number", Bool => "Bool", Null => "Null",
    OpenParen => "(", CloseParen => ")", OpenBrace => "{", CloseBrace => "}",
    OpenBracket => "[", CloseBracket => "]", Semicolon => ";", Dot => ".", Operator => "Operator",
    Punctuation => "Punctuation", SpecialVar => "SpecialVar", Identifier => "Identifier",
    QuotedIdentifier => "QuotedIdentifier", Keyword => "Keyword", Type => "Type", Bits => "Bits",
    Bytes => "Bytes", Builtin => "Builtin", Script => "Script", Statement => "Statement",
    CompositeIdentifier => "CompositeIdentifier", Parens => "Parens", Braces => "Braces",
    Brackets => "Brackets",
}

impl SqlNodeKind {
    fn is_comment(self) -> bool {
        matches!(self, Self::LineComment | Self::BlockComment)
    }

    fn is_identifier_part(self) -> bool {
        matches!(
            self,
            Self::Identifier | Self::QuotedIdentifier | Self::SpecialVar
        )
    }
}

/// A parser configured for one SQL dialect. Use [`SqlDialect::language`] for
/// a bundled dialect or [`Self::define`] for a custom one.
#[derive(Clone, Debug)]
pub struct SqlLanguage(Arc<Language>, Option<Arc<unit_syntax::Services>>);

#[derive(Debug)]
struct Language {
    raw_parser: Parser,
    lf_parser: OnceLock<Parser>,
    config: Arc<dialect::LexConfig>,
    flags: SqlDialectSpec<'static>,
    dialect: Option<SqlDialect>,
    strings: [Vec<u16>; 6],
    scalar_strings: OnceLock<Option<[String; 6]>>,
    scalar_words: OnceLock<Option<Vec<SqlWord>>>,
    unit_services: OnceLock<unit_syntax::Services>,
}

impl SqlLanguage {
    pub fn define(spec: SqlDialectSpec<'_>) -> Self {
        Self::new(spec, None)
    }

    fn new(spec: SqlDialectSpec<'_>, dialect: Option<SqlDialect>) -> Self {
        let strings = spec.strings().map(|s| s.encode_utf16().collect());
        Self::from_units(spec.with_strings([""; 6]), strings, dialect)
    }

    /// Define a dialect without decoding JavaScript strings.
    pub fn define_units(spec: SqlUnitDialectSpec<'_>) -> Self {
        Self::from_units(
            spec.with_strings([""; 6]),
            spec.strings().map(<[u16]>::to_vec),
            None,
        )
    }

    fn from_units(
        flags: SqlDialectSpec<'static>,
        strings: [Vec<u16>; 6],
        dialect: Option<SqlDialect>,
    ) -> Self {
        let config = Arc::new(dialect::LexConfig::new(
            flags.with_strings(strings.each_ref().map(Vec::as_slice)),
        ));
        Self(
            Arc::new(Language {
                raw_parser: sql_parser(&SqlTokenizer::stock(config.clone()), true, None, None),
                lf_parser: OnceLock::new(),
                config,
                flags,
                strings,
                dialect,
                scalar_strings: OnceLock::new(),
                scalar_words: OnceLock::new(),
                unit_services: OnceLock::new(),
            }),
            None,
        )
    }

    /// The original six strings, before defaults or word-table overrides.
    pub fn unit_spec(&self) -> SqlUnitDialectSpec<'_> {
        self.0
            .flags
            .with_strings(self.0.strings.each_ref().map(Vec::as_slice))
    }

    /// Return the scalar spec only if every string is representable.
    pub fn try_spec(&self) -> Option<SqlDialectSpec<'_>> {
        if let Some(dialect) = self.0.dialect {
            return Some(dialect.spec());
        }
        let strings = self
            .0
            .scalar_strings
            .get_or_init(|| {
                let [a, b, c, d, e, f] = self
                    .0
                    .strings
                    .each_ref()
                    .map(|s| String::from_utf16(s).ok());
                Some([a?, b?, c?, d?, e?, f?])
            })
            .as_ref()?;
        Some(
            self.0
                .flags
                .with_strings(strings.each_ref().map(String::as_str)),
        )
    }

    /// Scalar convenience for dialects defined with `define`.
    /// Panics for non-scalar strings. Use `try_spec` or `unit_spec` with unit input.
    pub fn spec(&self) -> SqlDialectSpec<'_> {
        self.try_spec().expect("non-scalar SQL spec: use unit_spec")
    }

    pub fn unit_words(&self) -> &[SqlWord<Vec<u16>>] {
        &self.0.config.words
    }

    /// Return the byte completion table only if all labels are representable.
    pub fn try_words(&self) -> Option<&[SqlWord]> {
        self.0
            .scalar_words
            .get_or_init(|| {
                self.unit_words()
                    .iter()
                    .map(|w| {
                        Some(SqlWord {
                            label: String::from_utf16(&w.label).ok()?,
                            kind: w.kind,
                        })
                    })
                    .collect()
            })
            .as_deref()
    }

    /// Scalar word labels. Panics for non-scalar labels; use `try_words` for unit input.
    pub fn words(&self) -> &[SqlWord] {
        self.try_words()
            .expect("non-scalar SQL labels: use unit_words")
    }

    /// Whether both handles use the same parser configuration and node types.
    pub fn same_configuration(&self, other: &Self) -> bool {
        std::ptr::eq(self.unit_services(), other.unit_services())
    }

    pub fn case_insensitive_identifiers(&self) -> bool {
        self.0.flags.case_insensitive_identifiers
    }

    pub fn parse(&self, text: Text) -> SqlDocument {
        self.parse_with_fragment(text, None)
    }

    /// Parse exact UTF-16 units with this dialect. Ranges and error offsets
    /// count units, including unpaired surrogates. Line breaks are not
    /// normalized, and only LF ends a line comment before EOF.
    ///
    /// The tree retains the configured node properties but has no editor checkpoints. Strict
    /// mode skips recovery. Permissive mode uses bounded grammar recovery,
    /// not the byte document's fallback. The native runtime can reach a
    /// limit or recover differently from Lezer. Use [`Self::utf16_extension`]
    /// to attach this parser and typed services to a lossless editor.
    pub fn parse_raw_utf16(&self, source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
        self.parse_utf16(source, strict)
    }

    fn lf_parser(&self) -> &Parser {
        if let Some(p) = self.1.as_ref().and_then(|s| s.parsers.as_ref()) {
            &p.1
        } else {
            self.0.lf_parser.get_or_init(|| {
                sql_parser(
                    &SqlTokenizer::stock(self.0.config.clone()),
                    false,
                    None,
                    None,
                )
            })
        }
    }

    /// Apply edits using verified LR prefixes and closed SQL subtrees in
    /// unchanged gaps. A grammar switch or scanner fallback starts fresh.
    pub fn reparse(
        &self,
        previous: &SqlDocument,
        changes: &ChangeSet,
    ) -> Result<SqlDocument, EditError> {
        let mut text = previous.text.clone();
        changes.apply_to(&mut text)?;
        let desc = changes.desc(previous.text.len())?;
        Ok(self.parse_with_fragment(text, Some((previous, &desc))))
    }

    fn parse_with_fragment(
        &self,
        text: Text,
        previous: Option<(&SqlDocument, &crate::ChangeDesc)>,
    ) -> SqlDocument {
        let previous = previous
            .filter(|(old, _)| std::ptr::eq(self.unit_services(), old.language.unit_services()));
        let raw = !text.has_explicit_lines();
        let parser = if raw {
            self.1
                .as_ref()
                .and_then(|s| s.parsers.as_ref())
                .map_or(&self.0.raw_parser, |p| &p.0)
        } else {
            self.lf_parser()
        };
        // DocInput presents recorded endings as LF but keeps CR in line content.
        let input = (!raw).then(|| NormalizedInput::for_text(&text, false));
        let source = input
            .as_ref()
            .map_or_else(|| text.as_str(), |input| input.text.as_ref());
        let original_byte = |at| input.as_ref().map_or(at, |input| input.original_byte(at));
        let mut gaps = Vec::new();
        let mut history = None;
        if let Some((prev, changes)) = previous
            && let Some(tree) = prev.tree.as_ref()
        {
            let old = prev
                .text
                .has_explicit_lines()
                .then(|| NormalizedInput::for_text(&prev.text, false));
            let map = |input: &Option<NormalizedInput<'_>>, at| {
                input.as_ref().map_or(at, |i| i.normalized_byte(at))
            };
            for (before, after) in changes.gaps() {
                let slice = &text.as_str()[after.clone()];
                let left = usize::from(!raw && after.start > 0 && slice.starts_with('\n'));
                let right = usize::from(!raw && after.end < text.len() && slice.ends_with('\r'));
                if slice.len() <= left + right {
                    continue;
                }
                let old_range = map(&old, before.start + left)..map(&old, before.end - right);
                let new_range = map(&input, after.start + left)..map(&input, after.end - right);
                gaps.push((old_range, new_range));
            }
            history = Some((tree.raw(), &prev.fragments));
        }
        let mut wrapped = None;
        let parsed = if self.has_wrappers() || self.custom_hooks() {
            self.wrapped_bytes(
                source,
                previous.and_then(|(old, _)| old.wrapped.as_deref()),
                &gaps,
            )
            .map(|(out, seed)| {
                wrapped = Some(Box::new(seed));
                (out, None)
            })
        } else {
            parser.raw().parse_sql_bytes(source, history, &gaps)
        };
        let (mut nodes, error, tree, fragments, reused_subtrees) = match parsed {
            Ok((output, error)) => {
                let tree = SyntaxTree::from_raw(output.tree);
                (
                    import_tree(tree.root()),
                    error.map(|e| e.map_offset(original_byte)),
                    Some(Box::new(tree)),
                    output.fragments,
                    output.reused,
                )
            }
            Err(error) => (
                recovery::parse(source, &self.0.config, raw),
                Some(error.map_offset(original_byte)),
                None,
                SqlFragments::default(),
                0,
            ),
        };
        if source.len() != text.len() {
            for node in &mut nodes {
                node.range = original_byte(node.range.start)..original_byte(node.range.end);
            }
        }
        let mut reuse = tree
            .as_deref()
            .map_or_else(ReuseStats::default, SyntaxTree::reuse_stats);
        reuse.resumed_at = original_byte(reuse.resumed_at);
        let highlights = highlight::collect(&nodes);
        let isolate_ranges = bidi::isolate_ranges(&nodes);
        SqlDocument {
            language: self.clone(),
            text,
            nodes,
            highlights,
            isolate_ranges,
            error,
            tree,
            fragments,
            reused_subtrees,
            reuse,
            wrapped,
        }
    }
}

// One byte-service step publishes the complete document. Use the service's
// composed change map, not viewport/dirty ranges, for fragment coordinates.
impl codemirror_language::ParseJob for SqlLanguage {
    type Tree = Arc<SqlDocument>;
    type Error = std::convert::Infallible;

    fn advance(
        &mut self,
        request: codemirror_language::ParseRequest<'_, Self::Tree>,
    ) -> Result<codemirror_language::ParseStep<Self::Tree>, Self::Error> {
        let previous = request
            .previous
            .zip(request.changes_since_previous)
            .map(|(old, desc)| (old.tree().as_ref(), desc));
        let doc = self.parse_with_fragment(request.text.clone(), previous);
        Ok(codemirror_language::ParseStep::publish(
            Arc::new(doc),
            request.text.len(),
        ))
    }

    fn restart(&mut self) {}
}

fn sql_parser(
    scanner: &SqlTokenizer,
    comment_breaks_on_cr: bool,
    buffer_length: Option<usize>,
    tracker: Option<&SqlContextTracker>,
) -> Parser {
    let tokens = scanner.scanner(comment_breaks_on_cr);
    let parser = codemirror_syntax::Parser::deserialize_with_hooks(
        GrammarSpec {
            tables: tables::TABLES,
            node_names: tables::NODE_NAMES,
            max_term: 38,
            repeat_node_count: tables::REPEAT_NODE_COUNT,
            tokenizers: &[Tokenizer::Internal(0), Tokenizer::External(tokens)],
            top_rule: tables::TOP_RULE,
            token_prec: 0,
        },
        &[],
    )
    .expect("valid pinned SQL grammar tables")
    .with_compact_transitions()
    .with_pruned_recovery();
    let parser = if let Some(t) = tracker {
        t.apply(parser)
    } else {
        parser
    };
    Parser::from_raw(if let Some(len) = buffer_length {
        parser.with_buffer_length(len)
    } else {
        parser
    })
}

#[derive(Debug)]
struct Node {
    kind: SqlNodeKind,
    range: Range<usize>,
    parent: Option<usize>,
    children: Vec<usize>,
}

impl Node {
    fn new(kind: SqlNodeKind, range: Range<usize>, parent: Option<usize>) -> Self {
        Self {
            kind,
            range,
            parent,
            children: Vec::new(),
        }
    }
}

fn import_tree(root: SyntaxNode<'_>) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut pending = vec![(root, None::<usize>)];
    while let Some((node, parent)) = pending.pop() {
        let id = nodes.len();
        nodes.push(Node::new(
            SqlNodeKind::from_term(node.term()),
            node.range(),
            parent,
        ));
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        pending.extend(node.children().rev().map(|child| (child, Some(id))));
    }
    nodes
}

/// A borrowed SQL syntax node. A zero-width error marks missing syntax.
#[derive(Clone, Copy, Debug)]
pub struct SqlNode<'a> {
    nodes: &'a [Node],
    id: usize,
}

impl<'a> SqlNode<'a> {
    fn data(self) -> &'a Node {
        &self.nodes[self.id]
    }

    pub fn kind(self) -> SqlNodeKind {
        self.data().kind
    }

    pub fn range(self) -> Range<usize> {
        self.data().range.clone()
    }

    pub fn parent(self) -> Option<Self> {
        self.data().parent.map(|id| Self { id, ..self })
    }

    fn ancestors(self) -> impl Iterator<Item = Self> {
        std::iter::successors(Some(self), |node| node.parent())
    }

    /// Direct children in source order, excluding whitespace.
    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.data()
            .children
            .iter()
            .map(move |&id| Self { id, ..self })
    }
}

/// One SQL document and its native syntax tree.
#[derive(Debug)]
pub struct SqlDocument {
    language: SqlLanguage,
    text: Text,
    nodes: Vec<Node>,
    highlights: Vec<HighlightSpan<'static>>,
    isolate_ranges: Vec<Range<usize>>,
    error: Option<ParseError>,
    tree: Option<Box<SyntaxTree>>,
    fragments: SqlFragments,
    reused_subtrees: usize,
    reuse: ReuseStats,
    wrapped: Option<Box<unit_syntax::wrapped::ByteSeed>>,
}

impl SqlDocument {
    /// Parse with StandardSQL.
    pub fn parse(text: Text) -> Self {
        Self::parse_with_dialect(text, SqlDialect::StandardSql)
    }

    pub fn parse_with_dialect(text: Text, dialect: SqlDialect) -> Self {
        dialect.language().parse(text)
    }

    pub fn reuse_stats(&self) -> ReuseStats {
        self.reuse
    }

    /// Number of standalone SQL reductions consumed without rescanning them.
    pub fn reused_subtrees(&self) -> usize {
        self.reused_subtrees
    }

    /// The LR result before projection to original byte positions. Absent for scanner fallback.
    pub fn parser_tree(&self) -> Option<&SyntaxTree> {
        self.tree.as_deref()
    }

    /// The strict parse error that caused local recovery, if any.
    pub fn parse_error(&self) -> Option<ParseError> {
        self.error
    }

    pub fn is_recovered(&self) -> bool {
        self.error.is_some()
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The root covers all bytes, including skipped whitespace.
    pub fn root(&self) -> SqlNode<'_> {
        SqlNode {
            nodes: &self.nodes,
            id: 0,
        }
    }

    /// All nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = SqlNode<'_>> {
        (0..self.nodes.len()).map(move |id| SqlNode { id, ..self.root() })
    }

    /// Return highlight spans clipped to a valid UTF-8 byte range.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        if !self.text.is_valid_range(range.clone()) {
            return None;
        }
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

    /// Expand one valid byte range to the next larger non-root node, as in
    /// `selectParentSyntax`. Return `None` if there is no larger node.
    pub fn parent_selection(&self, range: Range<usize>) -> Option<Range<usize>> {
        if !self.text.is_valid_range(range.clone()) {
            return None;
        }
        let mut node = self.resolve(range.start, Bias::Right);
        if range.is_empty() {
            let left = self.resolve(range.start, Bias::Left);
            if left.data().range.start >= node.data().range.start
                && left.data().range.end <= node.data().range.end
            {
                node = left;
            }
        }
        node.ancestors()
            .take_while(|node| node.id != 0)
            .find_map(|node| {
                let span = &node.data().range;
                (span.start <= range.start && span.end >= range.end && *span != range)
                    .then(|| span.clone())
            })
    }

    /// Expand each range and normalize the result. Return `None` for invalid
    /// selections or when no range can expand.
    pub fn select_parent_syntax(&self, selection: &EditorSelection) -> Option<EditorSelection> {
        selection
            .check(|pos| self.text.is_char_boundary(pos))
            .ok()?;
        let ranges = selection
            .ranges()
            .iter()
            .map(|&old| {
                self.parent_selection(old.range())
                    .map_or(old, |range| SelectionRange::new(range.start, range.end))
            })
            .collect();
        let expanded = EditorSelection::new(ranges, selection.main_index()).ok()?;
        (&expanded != selection).then_some(expanded)
    }

    /// Find a statement or block comment fold beginning on this line.
    /// A statement fold starts at the earlier of its first logical line end or
    /// 100 UTF-16 units from its start. Explicit text uses its stored line
    /// endings. Raw text also treats lone CR as a break for this query.
    /// The returned range uses original UTF-8 bytes.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.foldable_with_line_policy(line_start, line_end, true)
    }

    pub(crate) fn foldable_with_line_policy(
        &self,
        line_start: usize,
        line_end: usize,
        lone_cr_breaks: bool,
    ) -> Option<Range<usize>> {
        if !self.text.is_valid_range(line_start..line_end) {
            return None;
        }
        let lone_cr_breaks = lone_cr_breaks && !self.text.has_explicit_lines();
        let mut found = None;
        for node in self.resolve(line_end, Bias::Right).ancestors() {
            let span = &node.data().range;
            if found.is_some() && span.start < line_start {
                break;
            }
            if span.end <= line_end {
                continue;
            }
            let fold = match node.kind() {
                SqlNodeKind::Statement => {
                    let line = self.text.line_at(span.start)?;
                    let first = self.text.slice(span.start..line.range.end)?;
                    span.start + statement_fold_offset(first, lone_cr_breaks)?..span.end
                }
                SqlNodeKind::BlockComment if span.len() >= 4 => {
                    let comment = self.text.slice(span.clone())?;
                    // Even for an unclosed comment, upstream subtracts two units.
                    span.start + 2..span.start + before_utf16_suffix(comment, 2)?
                }
                _ => continue,
            };
            if (line_start..=line_end).contains(&fold.start)
                && line_end < fold.end
                && self.text.is_valid_range(fold.clone())
            {
                found = Some(fold);
            }
        }
        found
    }

    /// Compute continued statement indentation. Bracket groups have no
    /// separate indentation rule in the published SQL grammar.
    pub fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        let context = IndentContext::new(&self.text, position, settings, options)?;
        let mut statement = self
            .resolve(position, Bias::Inside)
            .ancestors()
            .find(|node| node.kind() == SqlNodeKind::Statement);
        if statement.is_none() {
            let before = self.resolve(position, Bias::Left);
            statement = before.ancestors().find(|node| {
                node.kind() == SqlNodeKind::Statement && incomplete_at_end(*node, position)
            });
        }
        let Some(node) = statement else {
            return Some(0);
        };
        let mut line = self.text.line_at(node.data().range.start)?;
        // A preceding statement or its child can cover the start of this line.
        loop {
            let at_start = self.resolve(line.range.start, Bias::Inside);
            if node.ancestors().any(|ancestor| ancestor.id == at_start.id) {
                break;
            }
            let previous = self.text.line_at(at_start.data().range.start)?;
            if previous.range.start >= line.range.start {
                break;
            }
            line = previous;
        }
        Some(
            context
                .line_indent(line.range.start, Assoc::Before)?
                .saturating_add(context.unit()),
        )
    }

    fn resolve(&self, pos: usize, bias: Bias) -> SqlNode<'_> {
        let mut node = self.root();
        loop {
            let children = &node.data().children;
            let at = children.partition_point(|&id| {
                let end = self.nodes[id].range.end;
                end < pos || (end == pos && bias != Bias::Left)
            });
            let Some(&id) = children.get(at) else { break };
            let span = &self.nodes[id].range;
            if span.is_empty() || span.start > pos || (span.start == pos && bias != Bias::Right) {
                break;
            }
            node = SqlNode { id, ..node };
        }
        node
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Bias {
    Left,
    Inside,
    Right,
}

fn incomplete_at_end(mut node: SqlNode<'_>, position: usize) -> bool {
    while let Some(last) = node
        .children()
        .next_back()
        .filter(|last| last.data().range.end == position)
    {
        if last.kind() == SqlNodeKind::Error && last.data().range.is_empty() {
            return true;
        }
        node = last;
    }
    false
}

fn statement_fold_offset(source: &str, lone_cr_breaks: bool) -> Option<usize> {
    let mut count = 100usize;
    for (byte, ch) in source.char_indices() {
        // Text already excludes LF and CRLF, but leaves lone CR in the line.
        if (lone_cr_breaks && ch == '\r') || count == 0 {
            return Some(byte);
        }
        count = count.checked_sub(ch.len_utf16())?;
    }
    Some(source.len())
}

fn before_utf16_suffix(source: &str, mut count: usize) -> Option<usize> {
    for (byte, ch) in source.char_indices().rev() {
        count = count.checked_sub(ch.len_utf16())?;
        if count == 0 {
            return Some(byte);
        }
    }
    None
}
