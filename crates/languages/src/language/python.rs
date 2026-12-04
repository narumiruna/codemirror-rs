//! Native Python language services based on `@codemirror/lang-python` 6.2.1
//! and `@lezer/python` 1.1.20. See `docs/licenses/codemirror-lang-python.txt`.
//!
//! The parser uses the published tables and native contextual tokenizers.
//! Positions are UTF-8 byte offsets in the original text. Raw text uses LF,
//! CRLF, and lone CR as line breaks. Explicitly stored lines keep their
//! original content for tokenization and their recorded bounds for queries.
//! Markdown mounts use the host separator policy for tokenization. The mounted
//! indentation, bracket, and fold services map child syntax back to the
//! original host bytes.
//! The strict parser runs on documents up to 1 MiB and tracks up to 256 nested
//! contexts, subject to the shared LR and GLR work limits. For unexpected tokens
//! in up to 64 KiB of newline-normalized input, it can retry with closing syntax
//! or retain a complete prefix.
//! Lexical highlights cover any unparsed text; they do not produce syntax
//! nodes or the same contextual tags as the full parse.
//!
//! Deterministic LR parses can reuse checkpoints in an unchanged prefix.
//! GLR and recovery run from scratch. A missing assignment value, member name
//! before a newline, semicolon, or end of input can retain its scope and later
//! syntax if recovery inserts just one zero-width error. This also applies to
//! a missing arithmetic operand or keyword value before a call's `,` or `)`,
//! a missing parameter default before a function's `,` or `)`, and a missing
//! colon before an indented function, class, or `for` suite (including a
//! `for` loop's `else` suite). If a suite has no indented statement, a single
//! insertion can preserve its empty body and the following dedented syntax.
//! An empty subscript can keep its real `]` and member indentation when the
//! missing index is the document's only error.
//! Other malformed input can still lose scope information.
//! Completion includes syntax-scoped local names, global names, and snippets.

use std::ops::Range;

use crate::{Assoc, ChangeSet, EditError, EditorState, Text};

use super::{
    HighlightSpan, IndentContext, IndentOptions, StreamSettings, lezer::ReuseStats,
    markdown::MarkdownSourceMap, wast::WastLinePolicy,
};

pub(super) mod brackets;
mod completion;
mod fallback;
mod highlight;
mod indent;
mod parser;
mod quotes;
mod tables;
mod tokens;
mod unit_indent;
mod unit_rows;
mod unit_syntax;

pub(super) use unit_syntax::unit_syntax_field;
pub use unit_syntax::{PythonLanguage, PythonUnitSyntax, python_language, python_syntax_utf16};

pub use completion::utf16;
pub use completion::{
    PythonSnippet, SNIPPETS, global_completion_source, local_completion_source,
    python_completion_snippet,
};
pub use parser::parse_raw_utf16;

/// The upstream language name.
pub const NAME: &str = "python";
pub const LINE_COMMENT: &str = "#";
pub const CLOSE_BRACKETS: [&str; 7] = ["(", "[", "{", "'", "\"", "'''", "\"\"\""];
pub const STRING_PREFIXES: [&str; 16] = [
    "f", "fr", "rf", "r", "u", "b", "br", "rb", "F", "FR", "RF", "R", "U", "B", "BR", "RB",
];

/// Whether the line from its start to the cursor triggers reindentation.
pub fn indent_on_input(line_prefix: &str) -> bool {
    let line = trim_space(line_prefix);
    matches!(
        line,
        "}" | "]" | ")" | "else:" | "elif " | "except " | "finally:"
    ) || line.strip_prefix("case").is_some_and(|tail| {
        tail.starts_with(js_space) && !tail.strip_suffix(':').unwrap_or(tail).contains(':')
    })
}

fn js_space(ch: char) -> bool {
    (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}'
}

fn trim_space(text: &str) -> &str {
    text.trim_start_matches(js_space)
}

#[derive(Debug)]
struct Node {
    term: u16,
    range: Range<usize>,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// A node in the native Python syntax tree.
#[derive(Clone, Copy, Debug)]
pub struct PythonNode<'a> {
    doc: &'a PythonDocument,
    id: usize,
}

impl<'a> PythonNode<'a> {
    fn data(self) -> &'a Node {
        &self.doc.nodes[self.id]
    }

    /// The name from the pinned grammar. `⚠` marks a native recovery region.
    pub fn name(self) -> &'static str {
        parser::name(self.data().term)
    }

    pub fn range(self) -> Range<usize> {
        self.data().range.clone()
    }

    pub fn parent(self) -> Option<Self> {
        self.data().parent.map(|id| Self { id, ..self })
    }

    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.data()
            .children
            .iter()
            .map(move |&id| Self { id, ..self })
    }

    /// The fold range for a node with an upstream fold rule.
    pub fn fold_range(self) -> Option<Range<usize>> {
        self.fold_range_with_eof(true)
    }

    fn fold_range_with_eof(self, includes_host_eof: bool) -> Option<Range<usize>> {
        let range = &self.data().range;
        let result = match self.name() {
            "ArrayExpression" | "DictionaryExpression" | "SetExpression" | "TupleExpression" => {
                let first = self.children().next()?;
                let last = self.children().next_back()?;
                first.data().range.end..last.data().range.start
            }
            "Body" => {
                let text = &self.doc.text;
                let end = if includes_host_eof && range.end == text.len() {
                    range.end
                } else if range.end > 0 && text.splits_raw_crlf(range.end - 1) {
                    range.end - 2
                } else {
                    text.as_str()[..range.end]
                        .char_indices()
                        .next_back()
                        .map_or(0, |(at, _)| at)
                };
                // A missing colon can put the Body start on a line break.
                // Skip one editor character without splitting a recorded CRLF.
                let width = 1 + usize::from(text.splits_raw_crlf(range.start + 1));
                (range.start + width)..end
            }
            "String" | "FormatString" => {
                self.doc.editor_lines().line_at(range.start)?.range.end..range.end
            }
            _ => return None,
        };
        (result.start < result.end).then_some(result)
    }
}

/// One Python document with a native syntax tree and highlight spans.
#[derive(Debug)]
pub struct PythonDocument {
    text: Text,
    editor_lines: Option<Text>,
    line_policy: WastLinePolicy,
    nodes: Vec<Node>,
    highlights: Vec<HighlightSpan<'static>>,
    recovered: bool,
    strict: Option<Box<parser::Cache>>,
}

impl PythonDocument {
    pub fn parse(text: Text) -> Self {
        Self::parse_with_prefix(text, None, WastLinePolicy::Default)
    }

    pub(super) fn parse_with_line_policy(text: Text, policy: WastLinePolicy) -> Self {
        Self::parse_with_prefix(text, None, policy)
    }

    /// Apply byte edits and parse the new document. Reuse a validated LR
    /// checkpoint before the first edit when possible. Invalid edits leave
    /// this document unchanged. GLR and recovered trees do not keep checkpoints.
    pub fn reparse(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        let first_edit = changes.changes().next().map(|(range, _)| range.start);
        let prefix = self.strict.as_deref().map(|cache| (cache, first_edit));
        Ok(Self::parse_with_prefix(text, prefix, self.line_policy))
    }

    /// LR checkpoint reuse in the last parse. The resume offset is in the
    /// original UTF-8 text, including CRLF. Native nodes and highlights are rebuilt.
    pub fn reuse_stats(&self) -> ReuseStats {
        self.strict
            .as_deref()
            .map_or_else(ReuseStats::default, |cache| cache.reuse)
    }

    fn parse_with_prefix(
        text: Text,
        prefix: Option<(&parser::Cache, Option<usize>)>,
        line_policy: WastLinePolicy,
    ) -> Self {
        let parsed = parser::parse(&text, prefix, line_policy);
        let mut doc = Self {
            editor_lines: (line_policy.lone_cr_breaks() && !text.has_explicit_lines())
                .then(|| super::line_projection::editor_lines(text.as_str()))
                .flatten(),
            text,
            line_policy,
            nodes: parsed.nodes,
            highlights: Vec::new(),
            recovered: parsed.recovered,
            strict: parsed.strict.map(Box::new),
        };
        doc.highlights = highlight::collect(doc.root());
        if let Some(start) = parsed.fallback_start {
            fallback::highlights(&mut doc.highlights, doc.text.as_str(), start);
        }
        doc
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    // In raw text, project lone CR without changing byte offsets.
    fn editor_lines(&self) -> &Text {
        self.editor_lines.as_ref().unwrap_or(&self.text)
    }

    /// Whether strict table parsing failed or reached a limit.
    pub fn is_recovered(&self) -> bool {
        self.recovered
    }

    /// The root covers the full document.
    pub fn root(&self) -> PythonNode<'_> {
        PythonNode { doc: self, id: 0 }
    }

    /// Nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl ExactSizeIterator<Item = PythonNode<'_>> {
        (0..self.nodes.len()).map(|id| PythonNode { doc: self, id })
    }

    /// Highlight spans clipped to a valid UTF-8 byte range.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text.slice(range.clone())?;
        let first = self
            .highlights
            .partition_point(|span| span.range.end <= range.start);
        let end = if range.is_empty() {
            first
        } else {
            self.highlights
                .partition_point(|span| span.range.start < range.end)
        };
        Some(
            self.highlights[first..end]
                .iter()
                .map(move |span| HighlightSpan {
                    range: span.range.start.max(range.start)..span.range.end.min(range.end),
                    tags: span.tags,
                }),
        )
    }

    /// Find a fold that starts on the given line and continues past its end.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.foldable_line(line_start, line_end, true)
    }

    pub(crate) fn foldable_in_markdown(
        &self,
        host: &Text,
        map: MarkdownSourceMap<'_>,
        line: Range<usize>,
    ) -> Option<Range<usize>> {
        if host.splits_raw_crlf(line.start) || host.splits_raw_crlf(line.end) {
            return None;
        }
        let (segment, offset) = map.segment_at(line.end, Assoc::Before)?;
        let start = offset + line.start.saturating_sub(segment.start);
        let end = offset + line.end - segment.start;
        // A Body that reaches child EOF can still end before the host fence.
        let includes_host_eof = map.bounds().end == host.len();
        let fold = self.foldable_line(start, end, includes_host_eof)?;
        let fold =
            map.source_offset(fold.start)..map.source_offset_with_side(fold.end, Assoc::Before);
        ((line.start..=line.end).contains(&fold.start)
            && line.end < fold.end
            && !host.splits_raw_crlf(fold.start)
            && !host.splits_raw_crlf(fold.end))
        .then_some(fold)
    }

    fn foldable_line(
        &self,
        line_start: usize,
        line_end: usize,
        includes_host_eof: bool,
    ) -> Option<Range<usize>> {
        self.text.slice(line_start..line_end)?;
        let mut found = None;
        for node in std::iter::successors(self.path(line_end).last(), |node| node.parent()) {
            // A fold on this line takes precedence over an enclosing node
            // that started on an earlier line, even if its fold starts here.
            if found.is_some() && node.data().range.start < line_start {
                break;
            }
            if let Some(range) = node.fold_range_with_eof(includes_host_eof)
                && (line_start..=line_end).contains(&range.start)
                && line_end < range.end
            {
                found = Some(range);
            }
        }
        found
    }

    /// Compute indentation in columns. Return `None` at an invalid byte
    /// offset or where upstream preserves the current indentation.
    pub fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        indent::indentation(self, position, settings, options)
    }

    pub(crate) fn indentation_in_markdown(
        &self,
        state: &EditorState,
        map: MarkdownSourceMap<'_>,
        lines: &IndentContext<'_>,
        from_left: bool,
    ) -> Option<usize> {
        let position = lines.position();
        let host = state.text();
        if host.splits_raw_crlf(position) {
            return None;
        }
        let explicit_lines;
        let lines = if self.line_policy.lone_cr_breaks() {
            lines
        } else {
            explicit_lines = IndentContext::new(host, position, lines.settings(), lines.options())?;
            &explicit_lines
        };
        indent::in_markdown(self, lines, map, from_left, &state.line_break())
    }

    fn resolve_at(&self, at: usize, side: Option<Assoc>) -> Option<PythonNode<'_>> {
        self.resolve_token_at(at, side, false)
    }

    fn resolve_bracket_at(&self, at: usize, side: Assoc) -> Option<PythonNode<'_>> {
        self.resolve_token_at(at, Some(side), true)
    }

    fn resolve_token_at(
        &self,
        at: usize,
        side: Option<Assoc>,
        brackets: bool,
    ) -> Option<PythonNode<'_>> {
        if !self.text.is_char_boundary(at) {
            return None;
        }
        let mut node = self.root();
        loop {
            let children = &node.data().children;
            let index = children.partition_point(|&child| {
                let end = self.nodes[child].range.end;
                end < at || (end == at && side != Some(Assoc::Before))
            });
            let Some(&child) = children.get(index) else {
                return Some(node);
            };
            let range = &self.nodes[child].range;
            if range.is_empty()
                || range.start > at
                || (range.start == at && side != Some(Assoc::After))
            {
                return Some(node);
            }
            let data = &self.nodes[child];
            if data.term == 0 {
                // The wrong call closer is a real bracket under an error node.
                // Other recovery regions can contain unparsed text.
                let [closer] = data.children.as_slice() else {
                    return None;
                };
                if !brackets
                    || node.data().term != tables::ARG_LIST
                    || self.nodes[*closer].term != parser::BRACKET_R
                    || self.nodes[*closer].range != data.range
                {
                    return None;
                }
            }
            node.id = child;
        }
    }

    fn path(&self, position: usize) -> impl Iterator<Item = PythonNode<'_>> {
        let mut next = Some(self.root());
        std::iter::from_fn(move || {
            let node = next?;
            let children = &node.data().children;
            let index = children.partition_point(|&id| self.nodes[id].range.end <= position);
            next = children.get(index).and_then(|&id| {
                (self.nodes[id].range.start < position).then_some(PythonNode { doc: self, id })
            });
            Some(node)
        })
    }
}
