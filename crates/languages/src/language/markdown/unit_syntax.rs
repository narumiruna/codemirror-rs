use std::{
    fmt,
    ops::Range,
    sync::{Arc, OnceLock},
};

use codemirror_state::{Assoc, ConfigurationError, utf16};

use crate::{
    LanguageData,
    language::lezer::{
        ConfiguredHighlights, ParseError, SyntaxNode, SyntaxTree, UnitNode, disjoint_contains,
        numeric_child_matches,
    },
    utf16::StateContext,
};

use super::{
    HighlightSpan, HighlightTag, MarkdownDialect, MarkdownNode, MarkdownNodeKind, MarkdownUnitCode,
    MarkdownUnitCodeSelection, MarkdownUnitJson, MarkdownUnitPendingCode, Text,
    commands::{MarkupSource, MarkupSyntax},
    highlight, markdown_data_facet_utf16, parse_root_to,
    unit_code::CodeOverlays,
    unit_html::{MarkdownHtml, MarkdownUnitHtml},
};

type Highlights = Vec<(Range<usize>, Vec<HighlightTag>)>;
type HtmlOverlays = Result<Vec<MarkdownUnitHtml>, ParseError>;

/// The original input, in the same UTF-16 coordinates used by the tree.
#[derive(Clone, Debug)]
pub enum MarkdownSyntaxSource {
    /// Only LF separates lines. CR, including the CR of CRLF, is content.
    Raw(Vec<u16>),
    /// Only stored breaks separate lines. Each occupies one code unit.
    Stored(utf16::Text),
}

/// A projection of a native Markdown tree into UTF-16.
///
/// CommonMark covers paragraphs, ATX and Setext headings, thematic breaks,
/// indented and fenced code, lists, and block quotes. Inline nodes include
/// emphasis, code, escapes, entities, hard breaks, links, and images.
/// Extended also covers GFM tables, tasks, strikethrough, bare URLs,
/// subscript, superscript, and emoji. The root is always the outer Markdown
/// tree. The stock editor attachment can publish HTML overlays. Configured
/// code parsers can publish overlays on fenced and indented code blocks.
///
/// Recognition is native (Pulldown blocks and the native inline scanner).
/// The node filter limits the output; it does not validate Markdown or
/// guarantee Lezer parity for arbitrary input.
#[derive(Clone)]
pub struct MarkdownUnitSyntax {
    source: MarkdownSyntaxSource,
    dialect: MarkdownDialect,
    pub(super) coverage: usize,
    pub(super) revision: Arc<crate::language::unit_language::viewport::Revision>,
    // Entry i is the shadow UTF-8 byte offset for source unit boundary i.
    offsets: Arc<[usize]>,
    shadow: Text,
    root: Arc<MarkdownNode>,
    highlights: OnceLock<Highlights>,
    html: Option<Arc<HtmlOverlays>>,
    pub(super) code: Arc<CodeOverlays>,
}

impl fmt::Debug for MarkdownUnitSyntax {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MarkdownUnitSyntax")
            .field("source", &self.source)
            .field("dialect", &self.dialect)
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl MarkdownUnitSyntax {
    /// Project CommonMark. See [`Self::parse_with_dialect`] for limits.
    pub fn parse(source: MarkdownSyntaxSource) -> Option<Self> {
        Self::parse_with_dialect(source, MarkdownDialect::CommonMark)
    }

    /// Return `None` for a node outside this slice, a range that cannot be
    /// mapped exactly, or inline content that could hit the depth limit.
    pub fn parse_with_dialect(
        source: MarkdownSyntaxSource,
        dialect: MarkdownDialect,
    ) -> Option<Self> {
        Self::parse_to(source, dialect, usize::MAX, Arc::default())
    }

    pub(super) fn parse_to(
        source: MarkdownSyntaxSource,
        dialect: MarkdownDialect,
        target: usize,
        revision: Arc<crate::language::unit_language::viewport::Revision>,
    ) -> Option<Self> {
        let stored;
        let lines = match &source {
            MarkdownSyntaxSource::Raw(units) => units.split(|&u| u == 10).collect(),
            MarkdownSyntaxSource::Stored(text) => {
                stored = text.to_lines();
                stored.iter().map(Vec::as_slice).collect::<Vec<_>>()
            }
        };
        let mut offsets = vec![0];
        let mut end = 0;
        let mut shadow = Vec::with_capacity(lines.len());
        for line in lines {
            if !shadow.is_empty() {
                end += 1;
                offsets.push(end);
            }
            let mut buf = String::with_capacity(line.len());
            for &unit in line {
                // JS's inline flanking checks see surrogate code units, not
                // scalar values. A private-use scalar is neither whitespace
                // nor punctuation. The shadow is never used as source text.
                let ch = char::from_u32(u32::from(unit)).unwrap_or('\u{e000}');
                buf.push(ch);
                end += ch.len_utf8();
                offsets.push(end);
            }
            shadow.push(buf);
        }
        let refs = shadow.iter().map(String::as_str).collect::<Vec<_>>();
        let text = Text::from_lines(&refs);
        let coverage = target.min(offsets.len() - 1);
        let stop_line = if coverage == offsets.len() - 1 {
            None
        } else {
            Some(text.line_at(offsets[coverage])?.range)
        };
        let mut root = parse_root_to(&text, 0..text.len(), dialect, stop_line);
        adjust_quote_list_starts(&mut root, &text);
        debug_assert_eq!(end, text.len());
        if !in_slice(&root, text.as_str(), &offsets, dialect) {
            return None;
        }
        Some(Self {
            source,
            dialect,
            coverage,
            revision,
            offsets: offsets.into(),
            shadow: text,
            root: Arc::new(root),
            highlights: OnceLock::new(),
            html: None,
            code: Arc::default(),
        })
    }

    pub(super) fn with_html(
        mut self,
        text: &utf16::Text,
        config: &MarkdownHtml,
    ) -> Result<Self, ConfigurationError> {
        let overlays = MarkdownUnitHtml::collect(&self, text, config.base());
        let overlays = match config {
            MarkdownHtml::Stock => overlays,
            MarkdownHtml::Configured(_) => Ok(overlays.map_err(ConfigurationError::StrictSyntax)?),
        };
        self.html = Some(Arc::new(overlays));
        Ok(self)
    }

    /// Read the published HTML overlays in document order without parsing.
    /// Direct parsing and the parser-only attachment return an empty slice.
    /// Stock HTML parse failures leave the outer tree intact; a configured
    /// HTML base must succeed before the state publishes this snapshot.
    pub fn html_overlays(&self) -> Result<&[MarkdownUnitHtml], &ParseError> {
        self.html.as_deref().map_or(Ok(&[]), Result::as_deref)
    }

    /// Find the overlay that owns this side of a UTF-16 position. Excluded
    /// gaps, such as quote marks, stay in Markdown even if HTML nodes span them.
    pub fn html_overlay_at(
        &self,
        position: usize,
        side: Assoc,
    ) -> Result<Option<&MarkdownUnitHtml>, &ParseError> {
        self.html_overlay_at_side(position, Some(side))
    }

    pub(in crate::language) fn html_overlay_at_side(
        &self,
        position: usize,
        side: Option<Assoc>,
    ) -> Result<Option<&MarkdownUnitHtml>, &ParseError> {
        let overlays = self.html_overlays()?;
        let index = overlays.partition_point(|html| {
            let end = html.host_range().end;
            end < position || (end == position && side != Some(Assoc::Before))
        });
        Ok(overlays
            .get(index)
            .filter(|html| html.contains(position, side)))
    }

    pub(super) fn with_code_languages(
        mut self,
        selection: &MarkdownUnitCodeSelection,
        reuse: Option<(&Self, &utf16::ChangeDesc)>,
        work: Option<&mut Vec<super::unit_code::CodeWork>>,
    ) -> Result<Self, ConfigurationError> {
        self.code = Arc::new(CodeOverlays::collect(&self, selection, reuse, work)?);
        Ok(self)
    }

    pub(super) fn mount_result(
        &mut self,
        work: super::unit_code::CodeWork,
        tree: super::unit_code::CodeOutput,
    ) {
        work.mount(
            Arc::get_mut(&mut self.code).expect("unpublished mounts"),
            tree,
        );
    }

    /// Requested prefix in document UTF-16 units. A block or token may end later.
    pub fn parsed_to(&self) -> usize {
        self.coverage
    }
    pub(super) fn is_complete(&self) -> bool {
        self.coverage == self.offsets.len() - 1
    }

    pub(super) fn top_level_block_at(
        &self,
        position: usize,
    ) -> Option<(MarkdownNodeKind, Range<usize>)> {
        let byte = self.shadow_byte_at(position)?;
        let index = self
            .root
            .children
            .partition_point(|child| child.range.end <= byte);
        let child = self
            .root
            .children
            .get(index)
            .filter(|child| child.range.start <= byte)?;
        Some((
            child.kind,
            self.unit_at_shadow_byte(child.range.start)?
                ..self.unit_at_shadow_byte(child.range.end)?,
        ))
    }

    pub(super) fn refresh_code(&self) -> Result<Option<Self>, ConfigurationError> {
        let Some(code) = self.code.refresh(&self.source)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            source: self.source.clone(),
            dialect: self.dialect,
            coverage: self.coverage,
            revision: self.revision.clone(),
            offsets: self.offsets.clone(),
            shadow: self.shadow.clone(),
            root: self.root.clone(),
            highlights: OnceLock::new(),
            html: self.html.clone(),
            code: Arc::new(code),
        }))
    }

    /// Read fences whose parser was pending when this snapshot was published.
    /// Ready loads stay in this list until an accepted refresh or edit.
    pub fn pending_code_overlays(&self) -> &[MarkdownUnitPendingCode] {
        &self.code.pending
    }

    /// Read complete code overlays in document order. Failed or empty blocks
    /// have no overlay. Direct parsing and default attachments have none.
    pub fn code_overlays(&self) -> &[MarkdownUnitCode] {
        &self.code.code
    }

    /// Find the code overlay for language data at this UTF-16 position. Both
    /// sides of a fenced `CodeText` edge enter the overlay if they enter the
    /// fenced block. Indented code uses the requested side of each edge.
    /// Gap interiors do not enter either type of overlay.
    pub fn code_overlay_at(&self, position: usize, side: Assoc) -> Option<&MarkdownUnitCode> {
        self.code_overlay_at_side(position, Some(side))
    }

    pub(in crate::language) fn code_overlay_at_side(
        &self,
        position: usize,
        side: Option<Assoc>,
    ) -> Option<&MarkdownUnitCode> {
        self.code_host_at(position, side)
            .filter(|overlay| overlay.contains(position, side))
    }

    pub(in crate::language) fn metadata_at(
        &self,
        state: &StateContext<'_>,
        position: usize,
        side: Option<Assoc>,
        numeric_side: f64,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        let code = if matches!(numeric_side, -1.0 | 0.0 | 1.0) {
            self.code_overlay_at_side(position, side)
        } else {
            self.code_overlay_at_numeric_side(position, side, numeric_side)
        };
        if let Some(code) = code {
            return code.data_at(state, position, side, numeric_side);
        }
        // Markdown's HTML overlays still use signed association.
        if let Ok(Some(overlay)) = self.html_overlay_at_side(position, side) {
            return overlay.html.data_at(state, position, side);
        }
        markdown_data_facet_utf16().read_utf16(state)
    }

    fn code_overlay_at_numeric_side(
        &self,
        position: usize,
        side: Option<Assoc>,
        numeric_side: f64,
    ) -> Option<&MarkdownUnitCode> {
        let code = self.code_overlays();
        if code.is_empty() {
            return None;
        }
        // Select the host branch before testing any overlay ranges. For
        // example, -2 can enter a quote mark that ends before the position.
        // Shadow boundaries preserve the order of source UTF-16 positions.
        let byte = self.shadow_byte_at(position)?;
        let mut node = self.root.as_ref();
        while let Some(child) = node
            .children()
            .find(|child| numeric_child_matches(child.range(), byte, numeric_side))
        {
            if matches!(
                child.kind(),
                MarkdownNodeKind::CodeBlock | MarkdownNodeKind::FencedCode
            ) {
                let start = self.unit_at_shadow_byte(child.range().start)?;
                let index = code
                    .binary_search_by_key(&start, |overlay| overlay.host_range().start)
                    .ok()?;
                let overlay = &code[index];
                return overlay.contains_ranges(position, side).then_some(overlay);
            }
            node = child;
        }
        None
    }

    fn code_host_at(&self, position: usize, side: Option<Assoc>) -> Option<&MarkdownUnitCode> {
        let index = self.code.code.partition_point(|overlay| {
            let end = overlay.host_range().end;
            end < position || (end == position && side != Some(Assoc::Before))
        });
        self.code.code.get(index)
    }

    /// Read the JSON subset of [`Self::code_overlays`] in document order.
    pub fn json_overlays(&self) -> &[MarkdownUnitJson] {
        &self.code.json
    }

    /// Find the JSON overlay for language data at this UTF-16 position.
    /// See [`Self::code_overlay_at`] for edge rules.
    pub fn json_overlay_at(&self, position: usize, side: Assoc) -> Option<&MarkdownUnitJson> {
        let start = self.code_overlay_at(position, side)?.host_range().start;
        let index = self
            .code
            .json
            .binary_search_by_key(&start, |overlay| overlay.host_range().start);
        index.ok().map(|index| &self.code.json[index])
    }

    pub(super) fn code_on_outer_stack(
        &self,
        position: usize,
        side: Option<Assoc>,
    ) -> Option<&MarkdownUnitCode> {
        self.code_host_at(position, side).filter(|overlay| {
            overlay_stack_contains(
                overlay.host_range(),
                overlay.included_ranges(),
                position,
                side,
            )
        })
    }

    pub(in crate::language) fn mounted_root_at(
        &self,
        position: usize,
        side: Option<Assoc>,
    ) -> Option<UnitNode<'_>> {
        let lookup_side = side.unwrap_or(Assoc::Before);
        self.code_root_at(position, side)
            .map(UnitNode::unmounted)
            .or_else(|| {
                self.html_overlay_at(position, lookup_side)
                    .ok()
                    .flatten()
                    .filter(|html| disjoint_contains(html.included_ranges(), position, side))
                    .map(UnitNode::markdown_html)
            })
    }

    pub(super) fn code_root_at(
        &self,
        position: usize,
        side: Option<Assoc>,
    ) -> Option<SyntaxNode<'_>> {
        self.code_content_at(position, side)
            .map(MarkdownUnitCode::root_in_source)
    }

    pub(in crate::language) fn code_content_at(
        &self,
        position: usize,
        side: Option<Assoc>,
    ) -> Option<&MarkdownUnitCode> {
        // Syntax resolution does not set EnterBracketed as metadata does.
        self.code_overlay_at(position, side.unwrap_or(Assoc::Before))
            .filter(|code| disjoint_contains(code.included_ranges(), position, side))
    }

    pub fn dialect(&self) -> MarkdownDialect {
        self.dialect
    }

    /// Borrow the original source. A stored input retains its break markers.
    pub fn source(&self) -> &MarkdownSyntaxSource {
        &self.source
    }

    /// Map any original code unit boundary to the private parser shadow.
    pub fn shadow_byte_at(&self, unit: usize) -> Option<usize> {
        self.offsets.get(unit).copied()
    }

    /// Reverse [`Self::shadow_byte_at`]. Bytes inside a shadow scalar have no
    /// corresponding code unit boundary.
    pub fn unit_at_shadow_byte(&self, byte: usize) -> Option<usize> {
        self.offsets.binary_search(&byte).ok()
    }

    /// Return the published Markdown and mounted tag spans in source units,
    /// clipped to `range`. This does not parse or install a highlighter.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        if range.start > range.end || range.end >= self.offsets.len() {
            return None;
        }
        let spans = self.highlights.get_or_init(|| {
            let outer = highlight::collect(&self.root)
                .into_iter()
                .map(|(span, tags)| {
                    let start = self
                        .unit_at_shadow_byte(span.start)
                        .expect("verified tag start");
                    let end = self
                        .unit_at_shadow_byte(span.end)
                        .expect("verified tag end");
                    (start..end, tags)
                })
                .collect();
            self.merge_overlay_highlights(outer)
        });
        Some(clipped_highlights(spans, range))
    }

    pub(in crate::language) fn highlight_overlays(
        &self,
    ) -> impl Iterator<Item = (&[Range<usize>], UnitNode<'_>, &SyntaxTree)> {
        self.html_overlays()
            .unwrap_or_default()
            .iter()
            .map(|html| {
                (
                    html.included_ranges(),
                    UnitNode::markdown_html(html),
                    html.tree(),
                )
            })
            .chain(self.code_overlays().iter().map(|code| {
                (
                    code.included_ranges(),
                    UnitNode::unmounted(code.root_in_source()),
                    code.tree(),
                )
            }))
    }

    fn merge_overlay_highlights(&self, outer: Highlights) -> Highlights {
        let mut overlays: Vec<_> = self.highlight_overlays().collect();
        if overlays.is_empty() {
            return outer;
        }
        overlays.sort_by_key(|(ranges, _, _)| ranges[0].start);
        let owned = |span: HighlightSpan<'_>| (span.range, span.tags.to_vec());
        let mut from = 0;
        let mut merged = Vec::new();
        for (ranges, root, _) in overlays {
            let inner = ConfiguredHighlights::build(root);
            for range in ranges {
                merged.extend(clipped_highlights(&outer, from..range.start).map(owned));
                merged.extend(inner.clipped(range.clone()).map(owned));
                from = range.end;
            }
        }
        merged.extend(clipped_highlights(&outer, from..self.offsets.len() - 1).map(owned));
        merged
    }

    /// Find a heading section or block fold starting on `line`. Use
    /// UTF-16 bounds from the original logical line. Return source units.
    pub fn foldable(&self, line: Range<usize>) -> Option<Range<usize>> {
        self.heading_fold(line.clone())
            .or_else(|| self.block_fold(line))
    }

    pub(super) fn heading_fold(&self, line: Range<usize>) -> Option<Range<usize>> {
        let line = self.shadow_range(line)?;
        self.source_range(self.root.heading_fold(line.start, line.end)?)
    }

    pub(super) fn block_fold(&self, line: Range<usize>) -> Option<Range<usize>> {
        self.block_fold_from(line, None)
    }

    pub(super) fn block_fold_from(
        &self,
        line: Range<usize>,
        inner: Option<Range<usize>>,
    ) -> Option<Range<usize>> {
        let line = self.shadow_range(line)?;
        let inner = inner.and_then(|range| self.shadow_range(range));
        let fold = self.root.block_fold_from(
            line.start,
            line.end,
            |position| {
                let position = self.unit_at_shadow_byte(position)?;
                let end = match &self.source {
                    MarkdownSyntaxSource::Raw(units) => units[position..]
                        .iter()
                        .position(|&unit| unit == 10)
                        .map_or(units.len(), |break_at| position + break_at),
                    MarkdownSyntaxSource::Stored(text) => text.line_at(position)?.range.end,
                };
                self.shadow_byte_at(end)
            },
            |kind| kind != MarkdownNodeKind::Task && kind.fold_block(),
            inner,
        )?;
        self.source_range(fold)
    }

    fn shadow_range(&self, line: Range<usize>) -> Option<Range<usize>> {
        if line.start > line.end {
            return None;
        }
        Some(self.shadow_byte_at(line.start)?..self.shadow_byte_at(line.end)?)
    }

    fn source_range(&self, range: Range<usize>) -> Option<Range<usize>> {
        Some(self.unit_at_shadow_byte(range.start)?..self.unit_at_shadow_byte(range.end)?)
    }

    pub(in crate::language) fn path(
        &self,
        pos: usize,
        side: Assoc,
    ) -> impl Iterator<Item = MarkdownNodeKind> {
        self.node_path(pos, side).map(MarkdownUnitNode::kind)
    }

    pub(in crate::language) fn node_path(
        &self,
        pos: usize,
        side: Assoc,
    ) -> impl Iterator<Item = MarkdownUnitNode<'_>> {
        self.shadow_byte_at(pos).into_iter().flat_map(move |byte| {
            self.root
                .path(byte, side == Assoc::Before)
                .map(|(node, _)| MarkdownUnitNode { syntax: self, node })
        })
    }

    pub(super) fn markup_syntax(&self) -> Option<MarkupSyntax<'_>> {
        let MarkdownSyntaxSource::Stored(text) = &self.source else {
            return None;
        };
        Some(MarkupSyntax {
            root: &self.root,
            lines: &self.shadow,
            source: MarkupSource::Units(text),
        })
    }

    pub fn root(&self) -> MarkdownUnitNode<'_> {
        MarkdownUnitNode {
            syntax: self,
            node: &self.root,
        }
    }
}

pub(super) fn overlay_stack_contains(
    host: Range<usize>,
    ranges: &[Range<usize>],
    position: usize,
    side: Option<Assoc>,
) -> bool {
    // Lezer adds a branch using host-relative overlay bounds, even when
    // the direct lookup stays in Markdown at a gap.
    let on_host = host.start < position || host.start == position && side == Some(Assoc::After);
    let relative = ranges[0].start - host.start..=ranges[ranges.len() - 1].end - host.start;
    on_host && relative.contains(&position)
}

fn clipped_highlights(
    spans: &Highlights,
    range: Range<usize>,
) -> impl Iterator<Item = HighlightSpan<'_>> {
    let first = spans.partition_point(|(span, _)| span.end <= range.start);
    let end = if range.is_empty() {
        first
    } else {
        spans.partition_point(|(span, _)| span.start < range.end)
    };
    spans[first..end]
        .iter()
        .map(move |(span, tags)| HighlightSpan {
            range: span.start.max(range.start)..span.end.min(range.end),
            tags,
        })
}

fn adjust_quote_list_starts(node: &mut MarkdownNode, source: &Text) {
    use MarkdownNodeKind::*;

    if node.kind == Blockquote {
        let units = source.as_str().as_bytes();
        let mut mark_end = None;
        for child in &mut node.children {
            if let Some(end) = mark_end.take()
                && matches!(child.kind, BulletList | OrderedList)
                && source
                    .line_at(end)
                    .is_some_and(|line| child.range.start <= line.range.end)
            {
                // A quote consumes one ASCII space, not a tab or a CR or LF
                // stored as content. The list and its first item retain the
                // unconsumed indentation. Their ListMark remains unchanged.
                let start = end + usize::from(units.get(end) == Some(&b' '));
                if start < child.range.start
                    && units[start..child.range.start]
                        .iter()
                        .all(|unit| matches!(unit, b' ' | b'\t' | b'\r' | b'\n'))
                    && let Some(item) = child.children.first_mut().filter(|item| {
                        item.kind == ListItem && item.range.start == child.range.start
                    })
                {
                    child.range.start = start;
                    item.range.start = start;
                }
            }
            mark_end = (child.kind == QuoteMark).then_some(child.range.end);
        }
    }
    for child in &mut node.children {
        adjust_quote_list_starts(child, source);
    }
}

fn in_slice(
    root: &MarkdownNode,
    shadow: &str,
    offsets: &[usize],
    dialect: MarkdownDialect,
) -> bool {
    use MarkdownNodeKind::*;

    let extended = dialect == MarkdownDialect::Extended;
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        let range = node.range();
        if range.start > range.end
            || offsets.binary_search(&range.start).is_err()
            || offsets.binary_search(&range.end).is_err()
        {
            return false;
        }
        let kind = node.kind();
        if kind == Paragraph
            || kind.heading_level().is_some()
            || extended && matches!(kind, Task | TableCell)
        {
            // The native scanner can omit innermost nodes at depth 96.
            // Counting candidate delimiters is a conservative upper bound.
            if shadow[range]
                .bytes()
                .filter(|b| matches!(b, b'*' | b'_') || extended && matches!(b, b'~' | b'[' | b']'))
                .nth(191)
                .is_some()
            {
                return false;
            }
        } else if !matches!(
            kind,
            Document
                | Blockquote
                | QuoteMark
                | BulletList
                | OrderedList
                | ListItem
                | ListMark
                | HorizontalRule
                | FencedCode
                | CodeBlock
                | CodeInfo
                | CodeText
                | CodeMark
                | HTMLBlock
                | HTMLTag
                | CommentBlock
                | Comment
                | ProcessingInstructionBlock
                | ProcessingInstruction
                | HeaderMark
                | Emphasis
                | StrongEmphasis
                | EmphasisMark
                | InlineCode
                | Link
                | Image
                | Autolink
                | URL
                | LinkMark
                | LinkLabel
                | LinkTitle
                | LinkReference
                | Escape
                | Entity
                | HardBreak
        ) && !(extended
            && matches!(
                kind,
                Strikethrough
                    | StrikethroughMark
                    | Table
                    | TableHeader
                    | TableRow
                    | TableDelimiter
                    | TaskMarker
                    | Subscript
                    | SubscriptMark
                    | Superscript
                    | SuperscriptMark
                    | Emoji
            ))
        {
            return false;
        }
        pending.extend(node.children());
    }
    true
}

/// A node whose half-open range refers only to the original UTF-16 text.
#[derive(Clone, Copy, Debug)]
pub struct MarkdownUnitNode<'a> {
    syntax: &'a MarkdownUnitSyntax,
    node: &'a MarkdownNode,
}

impl<'a> MarkdownUnitNode<'a> {
    pub fn kind(self) -> MarkdownNodeKind {
        self.node.kind()
    }

    pub fn range(self) -> Range<usize> {
        let range = self.node.range();
        self.syntax.unit_at_shadow_byte(range.start).unwrap()
            ..self.syntax.unit_at_shadow_byte(range.end).unwrap()
    }

    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.node.children().map(move |node| Self {
            syntax: self.syntax,
            node,
        })
    }
}
