//! Native source services for `@codemirror/lang-markdown` 6.5.2.
//! See `docs/licenses/codemirror-lang-markdown.txt` for pins and differences.
//!
//! CommonMark is the default, as in `markdown()`. The extended dialect adds
//! GFM and Pandoc-style scripts and emoji. All positions are original UTF-8
//! byte offsets, including in documents with CRLF or lone CR line breaks.
//! A quote marker can continue an already-open blockquote at any indentation.
//! Four or more columns of indentation still do not open a new blockquote.
//! HTML openers use ECMAScript whitespace where the pinned grammar accepts
//! whitespace in tags. This does not change the mounted HTML lexer.
//! A blank-terminated HTML block (CommonMark types 6 and 7) ends at a
//! stored line that contains only spaces or tabs, or when its container ends.
//! A content CR or complete quote prefix does not make the line blank.
//! The pin treats a stored line consisting of one LF as an empty line.
//! Recovery does not split lazy prose that crosses the quote boundary.
//! Link reference definitions are parsed at the start of a paragraph, before
//! Setext underlines and inline syntax. A label, destination, or title can
//! continue across a quote or list prefix. Labels need not be unique.

use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

use crate::{Assoc, ChangeSet, EditError, Text};

use super::{
    HighlightSpan, HighlightTag, LanguageData,
    line_projection::{NormalizedInput, editor_lines},
    wast::WastLinePolicy,
};

mod commands;
mod completion;
mod highlight;
mod incremental;
mod inline;
mod install;
mod mounts;
mod parser;
mod paste_link;
mod quotes;
mod selection;
mod table;
mod unit_code;
mod unit_commands;
mod unit_html;
mod unit_install;
mod unit_syntax;
mod unit_viewport;
pub use unit_viewport::{MarkdownCodeWorker, markdown_code_worker_utf16};

use super::line_projection::EditorOffsets;
pub(crate) use mounts::MarkdownSourceMap;
pub use mounts::{
    MarkdownCodeLanguages, MarkdownCodeLoad, MarkdownCodeParser, MarkdownCodeParserResolver,
    MarkdownCodeResolver, MarkdownCodeSelection, MarkdownCodeSelectionResolver, MarkdownMount,
    MarkdownParserConfig,
};

pub use commands::{
    MarkdownEdit, MarkdownMarkupCommand, MarkdownNewlineConfig, delete_markup_backward,
    insert_newline_continue_markup, insert_newline_continue_markup_command, markdown_keymap,
};
pub use completion::utf16::{markdown_completion_source_utf16, markdown_completion_support_utf16};
pub use completion::{markdown_completion_source, markdown_completion_start};
pub use install::{
    MarkdownCompletionSource, MarkdownConfig, configured_markdown_parser, markdown,
    markdown_completions, markdown_keymap_for, markdown_snapshot, markdown_with_parser,
    plan_markdown_markup, plan_markdown_paste, plan_markdown_refresh,
};
pub use paste_link::{paste_url_as_link, paste_url_as_link_utf16};
pub use selection::{select_markdown_parent_syntax, select_markdown_parent_syntax_utf16};
pub(super) use unit_code::MarkdownUnitCodeSelection;
pub use unit_code::{
    MarkdownJsonFence, MarkdownUnitCode, MarkdownUnitCodeChoice, MarkdownUnitCodeConfig,
    MarkdownUnitCodeLoad, MarkdownUnitCodeLoadResolver, MarkdownUnitCodeParser,
    MarkdownUnitCodeResolver, MarkdownUnitJson, MarkdownUnitPendingCode,
    markdown_code_catalog_loads_utf16, markdown_code_catalog_utf16,
};
pub use unit_commands::{
    delete_markup_backward_utf16, insert_newline_continue_markup_command_utf16,
    insert_newline_continue_markup_utf16,
};
pub(super) use unit_html::MarkdownHtml;
pub use unit_html::MarkdownUnitHtml;
pub use unit_install::{
    MarkdownUnitConfig, commonmark_utf16_extension, extended_markdown_utf16_extension,
    markdown_data_facet_utf16, markdown_syntax_utf16, markdown_utf16_configured,
    markdown_utf16_extension, markdown_utf16_with_code_language_resolver,
    markdown_utf16_with_code_languages, markdown_utf16_with_config,
    markdown_utf16_with_deferred_code_languages, markdown_utf16_with_html_base,
    markdown_utf16_with_json_fence, prepare_markdown_code_refresh_utf16,
};
pub(in crate::language) use unit_install::{syntax_in_context, unit_syntax_field};
pub use unit_syntax::{MarkdownSyntaxSource, MarkdownUnitNode, MarkdownUnitSyntax};

pub const NAME: &str = "markdown";
pub const BLOCK_COMMENT: (&str, &str) = ("<!--", "-->");

// ECMAScript \s is Unicode White_Space with BOM instead of NEL.
const ECMASCRIPT_WHITESPACE: &str = r"[\s\u{feff}--\u{85}]";

fn js_space(ch: char) -> bool {
    matches!(ch, '\u{0009}'..='\u{000d}' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

pub fn language_data() -> LanguageData {
    LanguageData::default().with("commentTokens", BLOCK_COMMENT)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MarkdownDialect {
    #[default]
    CommonMark,
    Extended,
}

macro_rules! node_kinds {
    ($($node:ident),+ $(,)?) => {
        /// A named syntax node from the Lezer Markdown grammar.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum MarkdownNodeKind { $($node),+ }

        impl MarkdownNodeKind {
            pub const fn name(self) -> &'static str {
                match self { $(Self::$node => stringify!($node)),+ }
            }
        }
    };
}

node_kinds!(
    Document,
    Paragraph,
    Blockquote,
    BulletList,
    OrderedList,
    ListItem,
    ATXHeading1,
    ATXHeading2,
    ATXHeading3,
    ATXHeading4,
    ATXHeading5,
    ATXHeading6,
    SetextHeading1,
    SetextHeading2,
    FencedCode,
    CodeBlock,
    HorizontalRule,
    HTMLBlock,
    CommentBlock,
    ProcessingInstructionBlock,
    LinkReference,
    Escape,
    Entity,
    HardBreak,
    Emphasis,
    StrongEmphasis,
    Link,
    Image,
    InlineCode,
    HTMLTag,
    Comment,
    ProcessingInstruction,
    Autolink,
    URL,
    HeaderMark,
    QuoteMark,
    ListMark,
    LinkMark,
    EmphasisMark,
    CodeMark,
    CodeText,
    CodeInfo,
    LinkLabel,
    LinkTitle,
    Strikethrough,
    StrikethroughMark,
    Table,
    TableHeader,
    TableRow,
    TableCell,
    TableDelimiter,
    Task,
    TaskMarker,
    Subscript,
    SubscriptMark,
    Superscript,
    SuperscriptMark,
    Emoji,
);

use MarkdownNodeKind::*;

impl MarkdownNodeKind {
    pub const fn heading_level(self) -> Option<u8> {
        Some(match self {
            ATXHeading1 | SetextHeading1 => 1,
            ATXHeading2 | SetextHeading2 => 2,
            ATXHeading3 => 3,
            ATXHeading4 => 4,
            ATXHeading5 => 5,
            ATXHeading6 => 6,
            _ => return None,
        })
    }

    const fn fold_block(self) -> bool {
        matches!(
            self,
            Paragraph
                | Blockquote
                | ListItem
                | FencedCode
                | CodeBlock
                | HorizontalRule
                | HTMLBlock
                | CommentBlock
                | ProcessingInstructionBlock
                | LinkReference
                | Table
                | Task
        )
    }
}

/// One syntax node with source-ordered children. Plain text is not a node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MarkdownNode {
    kind: MarkdownNodeKind,
    range: Range<usize>,
    children: Vec<Self>,
}

impl MarkdownNode {
    fn new(kind: MarkdownNodeKind, range: Range<usize>, children: Vec<Self>) -> Self {
        Self {
            kind,
            range,
            children,
        }
    }

    fn leaf(kind: MarkdownNodeKind, range: Range<usize>) -> Self {
        Self::new(kind, range, Vec::new())
    }

    fn shift(&mut self, offset: isize) {
        if offset == 0 {
            return;
        }
        let shift = |position: usize| {
            position
                .checked_add_signed(offset)
                .expect("shifted Markdown range")
        };
        self.range = shift(self.range.start)..shift(self.range.end);
        for child in &mut self.children {
            child.shift(offset);
        }
    }

    pub fn kind(&self) -> MarkdownNodeKind {
        self.kind
    }

    /// The node's range in original UTF-8 bytes. A list item can start before
    /// its `ListMark`, including at a tab after an opening quote marker.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    pub fn children(&self) -> impl DoubleEndedIterator<Item = &Self> + ExactSizeIterator {
        self.children.iter()
    }

    fn heading_fold(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        let heading_path = self.path(line_end, true).collect::<Vec<_>>();
        for (node, following) in heading_path
            .into_iter()
            .rev()
            .take_while(|(node, _)| node.range.start >= line_start)
        {
            if let Some(level) = node.kind.heading_level() {
                let last = following
                    .iter()
                    .take_while(|next| next.kind.heading_level().is_none_or(|l| l > level))
                    .last()
                    .unwrap_or(node);
                if last.range.end > line_end {
                    return Some(line_end..last.range.end);
                }
            }
        }
        None
    }

    fn block_fold(
        &self,
        line_start: usize,
        line_end: usize,
        line_end_at: impl Fn(usize) -> Option<usize>,
    ) -> Option<Range<usize>> {
        self.block_fold_from(
            line_start,
            line_end,
            line_end_at,
            MarkdownNodeKind::fold_block,
            None,
        )
    }

    fn block_fold_from(
        &self,
        line_start: usize,
        line_end: usize,
        line_end_at: impl Fn(usize) -> Option<usize>,
        can_fold: impl Fn(MarkdownNodeKind) -> bool,
        mut fold: Option<Range<usize>>,
    ) -> Option<Range<usize>> {
        let path = self.path(line_end, false).collect::<Vec<_>>();
        for (node, _) in path.into_iter().rev() {
            if fold.is_some() && node.range.start < line_start {
                break;
            }
            if can_fold(node.kind) && node.range.end > line_end {
                let start = line_end_at(node.range.start)?;
                if (line_start..=line_end).contains(&start) {
                    fold = Some(start..node.range.end);
                }
            }
        }
        fold
    }

    fn path(&self, position: usize, left: bool) -> impl Iterator<Item = (&Self, &[Self])> {
        let mut next = Some((self, &[][..]));
        std::iter::from_fn(move || {
            let (node, following) = next?;
            let i = node.children.partition_point(|child| {
                child.range.end < position || (!left && child.range.end == position)
            });
            next = node
                .children
                .get(i)
                .filter(|child| {
                    child.range.start < position || (!left && child.range.start == position)
                })
                .map(|child| (child, &node.children[i + 1..]));
            Some((node, following))
        })
    }
}

/// Source ranges for an optional nested language. They exclude the host's
/// markup. Use [`MarkdownDocument::mounts`] to run the embedded parsers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MarkdownOverlay<'a> {
    Code {
        info: &'a str,
        ranges: Vec<Range<usize>>,
    },
    Html {
        ranges: Vec<Range<usize>>,
    },
}

/// A parsed Markdown document and its language services.
#[derive(Clone, Debug)]
pub struct MarkdownDocument {
    text: Text,
    editor_lines: Option<Text>,
    mount_line_policy: WastLinePolicy,
    dialect: MarkdownDialect,
    tree: Arc<MarkdownTree>,
    pending_code: Arc<[mounts::PendingCodeMount]>,
    editor_offsets: OnceLock<Arc<EditorOffsets>>,
    parsed_bytes: usize,
    reused_blocks: usize,
}

#[derive(Debug)]
struct MarkdownTree {
    root: MarkdownNode,
    highlights: Vec<(Range<usize>, Vec<HighlightTag>)>,
}

impl MarkdownDocument {
    pub fn parse(text: Text) -> Self {
        Self::parse_with_dialect(text, MarkdownDialect::CommonMark)
    }

    pub fn parse_with_dialect(text: Text, dialect: MarkdownDialect) -> Self {
        let lines = raw_editor_lines(&text);
        let root = parse_root(lines.as_ref().unwrap_or(&text), 0..text.len(), dialect);
        let parsed_bytes = text.len();
        Self::from_root(text, lines, dialect, root, parsed_bytes, 0)
    }

    /// Apply the changes and reuse unchanged root blocks at safe boundaries.
    /// The dialect does not change. Some edits require a full parse.
    pub fn reparse(&self, changes: &ChangeSet) -> Result<Self, EditError> {
        let mut ranges = changes.changes().map(|(range, _)| range);
        let Some(first) = ranges.next() else {
            let mut doc = self.clone();
            doc.parsed_bytes = 0;
            doc.reused_blocks = self.root().children.len();
            return Ok(doc);
        };
        let changed = first.start..ranges.last().unwrap_or(first).end;
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        let lines = raw_editor_lines(&text);
        let source = lines.as_ref().unwrap_or(&text);
        // Switching between raw and indexed text can reclassify an untouched CR.
        let projection_changed = self.text.has_explicit_lines() != text.has_explicit_lines()
            && (self.editor_lines.is_some() || lines.is_some());
        let (root, parsed_bytes, reused_blocks) =
            if projection_changed || incremental::changes_line_seam(self.text.as_str(), changes) {
                (
                    parse_root(source, 0..text.len(), self.dialect),
                    text.len(),
                    0,
                )
            } else {
                incremental::reparse(
                    self.root(),
                    self.syntax_lines(),
                    source,
                    changes,
                    changed,
                    self.dialect,
                )
            };
        Ok(
            Self::from_root(text, lines, self.dialect, root, parsed_bytes, reused_blocks)
                .with_mounted_line_policy(self.mount_line_policy),
        )
    }

    pub(crate) fn with_mounted_line_policy(mut self, policy: WastLinePolicy) -> Self {
        self.mount_line_policy = policy;
        self
    }

    fn from_root(
        text: Text,
        editor_lines: Option<Text>,
        dialect: MarkdownDialect,
        root: MarkdownNode,
        parsed_bytes: usize,
        reused_blocks: usize,
    ) -> Self {
        let highlights = highlight::collect(&root);
        Self {
            text,
            editor_lines,
            mount_line_policy: WastLinePolicy::Default,
            dialect,
            tree: Arc::new(MarkdownTree { root, highlights }),
            pending_code: Arc::default(),
            editor_offsets: OnceLock::new(),
            parsed_bytes,
            reused_blocks,
        }
    }

    /// Original source bytes sent to the parser, including a failed attempt to reuse the suffix.
    pub fn parsed_bytes(&self) -> usize {
        self.parsed_bytes
    }

    /// Root blocks copied from the previous tree without parsing their text.
    pub fn reused_blocks(&self) -> usize {
        self.reused_blocks
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    fn editor_offsets(&self) -> &EditorOffsets {
        self.editor_offsets
            .get_or_init(|| Arc::new(EditorOffsets::for_text(&self.text)))
    }

    pub(crate) fn mounted_sublanguage_position(&self, at: usize, origin: usize) -> usize {
        let offsets = self.editor_offsets();
        // CodeMirror calls top.resolve(pos - top.from, side) on a node whose
        // positions still refer to the host. The subtraction uses UTF-16.
        offsets.source(offsets.editor(at) - offsets.editor(origin))
    }

    pub(crate) fn indent_overlay_at(&self, at: usize, bounds: Range<usize>) -> bool {
        let Some((fence, _)) = self.path(at, false).find(|(node, _)| {
            matches!(
                node.kind,
                MarkdownNodeKind::FencedCode | MarkdownNodeKind::CodeBlock
            )
        }) else {
            return false;
        };
        if bounds.start < fence.range.start || bounds.end > fence.range.end {
            return false;
        }
        let offsets = self.editor_offsets();
        let origin = offsets.editor(fence.range.start);
        // At a segment edge, the pinned resolveStack fallback compares the
        // absolute query with the fence-relative overlay range in UTF-16.
        (offsets.editor(bounds.start) - origin..=offsets.editor(bounds.end) - origin)
            .contains(&offsets.editor(at))
    }

    pub(super) fn projected_lines(&self) -> Option<&Text> {
        self.editor_lines.as_ref()
    }

    fn syntax_lines(&self) -> &Text {
        self.projected_lines().unwrap_or(&self.text)
    }

    pub fn root(&self) -> &MarkdownNode {
        &self.tree.root
    }

    /// All syntax nodes in pre-order, with each parent before its children.
    pub fn nodes(&self) -> impl Iterator<Item = &MarkdownNode> {
        let mut stack = vec![std::slice::from_ref(self.root()).iter()];
        std::iter::from_fn(move || {
            loop {
                if let Some(node) = stack.last_mut()?.next() {
                    if !node.children.is_empty() {
                        stack.push(node.children.iter());
                    }
                    return Some(node);
                }
                stack.pop();
            }
        })
    }

    /// Return the deepest node covering this position. At a boundary, prefer
    /// the node ending there when `left` is true, and the node starting there otherwise.
    pub fn node_at(&self, position: usize, left: bool) -> Option<&MarkdownNode> {
        self.text
            .as_str()
            .is_char_boundary(position)
            .then(|| self.path(position, left).last().unwrap().0)
    }

    /// Get source highlights clipped to a valid UTF-8 byte range.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        self.text.slice(range.clone())?;
        let highlights = &self.tree.highlights;
        let first = highlights.partition_point(|(span, _)| span.end <= range.start);
        let end = if range.is_empty() {
            first
        } else {
            highlights.partition_point(|(span, _)| span.start < range.end)
        };
        Some(
            highlights[first..end]
                .iter()
                .map(move |(span, tags)| HighlightSpan {
                    range: span.start.max(range.start)..span.end.min(range.end),
                    tags,
                }),
        )
    }

    /// Find a section or block fold starting on this line and ending after it.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.text.slice(line_start..line_end)?;
        self.heading_fold(line_start, line_end)
            .or_else(|| self.block_fold(line_start, line_end))
    }

    pub(crate) fn heading_fold(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.root().heading_fold(line_start, line_end)
    }

    pub(crate) fn block_fold_with_inner(
        &self,
        start: usize,
        end: usize,
        inner: Range<usize>,
    ) -> Option<Range<usize>> {
        self.root().block_fold_from(
            start,
            end,
            |at| Some(self.syntax_lines().line_at(at)?.range.end),
            MarkdownNodeKind::fold_block,
            Some(inner),
        )
    }

    pub(crate) fn block_fold(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        self.root().block_fold(line_start, line_end, |position| {
            Some(self.syntax_lines().line_at(position)?.range.end)
        })
    }

    /// Markdown's root indent rule preserves the existing indentation.
    /// Return `None` also for invalid positions. Use the markup edit service
    /// to continue an existing list or blockquote on a new line.
    pub fn indentation(&self, _position: usize) -> Option<usize> {
        None
    }

    /// Return the code and HTML source regions available to nested parsers.
    /// Blank lines inside indented code contribute the line break, not the
    /// indentation or quote markers.
    pub fn overlays(&self) -> impl Iterator<Item = MarkdownOverlay<'_>> {
        self.nodes().filter_map(|node| match node.kind {
            FencedCode | CodeBlock => {
                let info = node
                    .children()
                    .find(|child| child.kind == CodeInfo)
                    .and_then(|child| self.text.slice(child.range()))
                    .unwrap_or("");
                let ranges = node
                    .children()
                    .filter(|child| child.kind == CodeText)
                    .map(MarkdownNode::range)
                    .collect();
                Some(MarkdownOverlay::Code { info, ranges })
            }
            HTMLBlock | HTMLTag | CommentBlock => {
                let mut from = node.range.start;
                let mut ranges = Vec::new();
                for child in node.children() {
                    if from < child.range.start {
                        ranges.push(from..child.range.start);
                    }
                    from = child.range.end;
                }
                if from < node.range.end {
                    ranges.push(from..node.range.end);
                }
                Some(MarkdownOverlay::Html { ranges })
            }
            _ => None,
        })
    }

    // The side must reach the owning fence, even if it points out of the
    // segment. At the end of an unclosed fence, only Before reaches it.
    pub(crate) fn fenced_segment_endpoint(
        &self,
        position: usize,
        side: Assoc,
    ) -> Option<Range<usize>> {
        let (fence, _) = self
            .path(position, side == Assoc::Before)
            .find(|(node, _)| node.kind == FencedCode)?;
        let endpoint = |node: &MarkdownNode| match side {
            Assoc::Before => node.range.start,
            Assoc::After => node.range.end,
        };
        let first = fence
            .children
            .partition_point(|node| endpoint(node) < position);
        fence.children[first..]
            .iter()
            .take_while(|node| endpoint(node) == position)
            .find(|node| node.kind == CodeText && !node.range.is_empty())
            .map(MarkdownNode::range)
    }

    fn path(
        &self,
        position: usize,
        left: bool,
    ) -> impl Iterator<Item = (&MarkdownNode, &[MarkdownNode])> {
        self.root().path(position, left)
    }
}

fn raw_editor_lines(text: &Text) -> Option<Text> {
    if text.has_explicit_lines() {
        None
    } else {
        editor_lines(text.as_str())
    }
}

fn parse_root(text: &Text, range: Range<usize>, dialect: MarkdownDialect) -> MarkdownNode {
    parse_root_to(text, range, dialect, None)
}

fn parse_root_to(
    text: &Text,
    range: Range<usize>,
    dialect: MarkdownDialect,
    stop_line: Option<Range<usize>>,
) -> MarkdownNode {
    let source = &text.as_str()[range.clone()];
    let (input, blocks) = if text.has_explicit_lines() {
        let input = NormalizedInput::with_crlf_filter(source, false, |at| {
            text.splits_raw_crlf(range.start + at + 1)
        });
        let blocks = project_block_lines(text, range, &input);
        (input, blocks)
    } else {
        // Use one LF per logical break and restore the original CRLF offsets.
        (NormalizedInput::new(source), None)
    };
    let blocks = blocks.as_deref().unwrap_or(&input.text);
    let end = stop_line.map_or(blocks.len(), |line| {
        parser::block_line_end(
            blocks,
            input.normalized_byte(line.start)..input.normalized_byte(line.end),
        )
    });
    let mut root = parser::parse(&blocks[..end], &input.text[..end], dialect);
    if input.text.len() != source.len() {
        restore_ranges(&mut root, &input);
    }
    root
}

// Both pulldown and the block recovery helpers split on newline bytes. Treat
// CR and LF inside a stored line as horizontal whitespace in that layer only.
// The inline scanner and mounts still see the original content bytes.
fn project_block_lines(
    text: &Text,
    range: Range<usize>,
    input: &NormalizedInput<'_>,
) -> Option<String> {
    let first = text.line_at(range.start).unwrap();
    let last = text.line_at(range.end).unwrap().number;
    let raw = text.as_str().as_bytes();
    let mut start = first.range.start;
    let mut projected = None;
    for line in text.iter_line_range(first.number..last + 1).unwrap() {
        let end = start + line.len();
        let from = start.max(range.start);
        let to = end.min(range.end);
        if from < to {
            for (at, _) in line[from - start..to - start].match_indices(['\r', '\n']) {
                let at = input.normalized_byte(from + at - range.start);
                projected.get_or_insert_with(|| input.text.as_bytes().to_vec())[at] = b' ';
            }
        }
        // A CR excluded from the line content begins a recorded CRLF ending.
        start = end + 1 + usize::from(raw.get(end) == Some(&b'\r'));
    }
    projected.map(|bytes| String::from_utf8(bytes).expect("only ASCII newline bytes changed"))
}

fn restore_ranges(node: &mut MarkdownNode, input: &NormalizedInput<'_>) {
    node.range = input.original_byte(node.range.start)..input.original_byte(node.range.end);
    for child in &mut node.children {
        restore_ranges(child, input);
    }
}
