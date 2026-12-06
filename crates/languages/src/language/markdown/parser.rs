use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Parser, RefDefs, Tag};

use super::{MarkdownDialect, MarkdownNode as Node, MarkdownNodeKind::*, inline, table};

mod html;
mod ordered;

#[derive(Clone, Copy)]
struct BlockContent<'a> {
    original: &'a str,
    tables: bool,
}

pub(super) fn parse(
    source: &str,
    inline_source: &str,
    dialect: MarkdownDialect,
    utf16: bool,
) -> Node {
    let content = BlockContent {
        original: inline_source,
        tables: dialect == MarkdownDialect::Extended,
    };
    let mut parser = Parser::new(source).into_offset_iter();
    let root = parse_blocks(source, &mut parser, &[]);
    let tabs = if source.contains(">\t") {
        quote_list_tabs(source, &root)
    } else {
        Vec::new()
    };
    let (mut root, mut recovery) = if tabs.is_empty() {
        recover_tree(source, root, content, parser.reference_definitions(), &[])
    } else {
        parse_projected(source, content, &tabs, &[], &[], &[])
    };
    let mut block_edits = std::mem::take(&mut recovery.item_gaps);
    if !block_edits.is_empty() {
        (root, recovery) = parse_projected(source, content, &tabs, &[], &[], &block_edits);
    }
    // Collect all visible reference breaks in one pass and apply them in a
    // second pass. Do not reparse repeatedly: each pass scans the whole input.
    let breaks = std::mem::take(&mut recovery.reference_breaks);
    if !breaks.is_empty() {
        (root, recovery) = parse_projected(source, content, &tabs, &breaks, &[], &block_edits);
    }
    let html = html::edits(source, inline_source, &root);
    if !html.is_empty() {
        block_edits.extend(html);
        (root, recovery) = parse_projected(source, content, &tabs, &breaks, &[], &block_edits);
    }
    if utf16 {
        let interruptions = ordered::interruptions(source, &root);
        if !interruptions.is_empty() {
            let parse_ordered = |edits: &[_]| {
                parse_projected(source, content, &tabs, &breaks, &interruptions, edits)
            };
            let (mut candidate, mut projected) = parse_ordered(&block_edits);
            // An inserted paragraph break can expose a new empty item.
            if !projected.item_gaps.is_empty() {
                block_edits.append(&mut projected.item_gaps);
                (candidate, projected) = parse_ordered(&block_edits);
            }
            if ordered::recognized(&candidate, &interruptions) {
                (root, recovery) = (candidate, projected);
            }
        }
    }
    recovery.marks.sort_unstable();
    recovery.marks.dedup();
    inline::scan_tree(source, inline_source, &mut root, dialect, &recovery.marks);
    if !recovery.marks.is_empty() {
        trim_indented_code_list_tails(source, &mut root, &recovery.marks);
        for mark in recovery.marks {
            inject(&mut root, Node::leaf(QuoteMark, mark..mark + 1));
        }
        trim_quoted_list_ends(source, &mut root);
    }
    root
}

// Lezer buffers quote marks on blank lines after indented code until it
// knows which containers continue. A list that closes before the marks
// are added does not own them. Shorten only its blank tail so the surviving
// container takes the marks. Leave the code and its ranges intact.
fn trim_indented_code_list_tails(source: &str, node: &mut Node, marks: &[usize]) -> bool {
    let list = matches!(node.kind, ListItem | OrderedList | BulletList);
    if !list && !matches!(node.kind, Document | Blockquote) {
        return node.kind == CodeBlock;
    }
    let Some((last, earlier)) = node.children.split_last_mut() else {
        return false;
    };
    for child in earlier {
        trim_indented_code_list_tails(source, child, marks);
    }
    let ends_in_code = trim_indented_code_list_tails(source, last, marks);
    if list && ends_in_code && last.range.end < node.range.end {
        let start = last.range.end;
        let end = node.range.end;
        let next_mark = marks.partition_point(|&mark| mark < start);
        let tail = &source[start..end];
        if marks.get(next_mark).is_some_and(|&mark| mark < end)
            && tail.starts_with('\n')
            && tail
                .bytes()
                .all(|b| matches!(b, b'\n' | b' ' | b'\t' | b'>'))
        {
            node.range.end = start;
        }
    }
    list && ends_in_code
}

// A blank continuation line contributes its quote mark to the list, but
// the padding after the mark belongs only to the quote. Keep the original
// ends until after mark injection so the list still owns the mark itself.
// Return whether a parent list can use this node as its end on that line.
fn trim_quoted_list_ends(source: &str, node: &mut Node) -> bool {
    let list = matches!(node.kind, ListItem | OrderedList | BulletList);
    if !list && !matches!(node.kind, Document | Blockquote) {
        return node.kind == QuoteMark;
    }
    let Some((last, earlier)) = node.children.split_last_mut() else {
        return false;
    };
    for child in earlier {
        trim_quoted_list_ends(source, child);
    }
    let quote_end = trim_quoted_list_ends(source, last);
    if list
        && quote_end
        && source[last.range.end..node.range.end]
            .bytes()
            .all(|b| matches!(b, b' ' | b'\t'))
    {
        node.range.end = last.range.end;
        return true;
    }
    false
}

fn parse_projected(
    source: &str,
    content: BlockContent<'_>,
    tabs: &[(usize, usize)],
    breaks: &[ReferenceBreak],
    interruptions: &[ordered::Interruption],
    block_edits: &[(usize, BlockEdit)],
) -> (Node, BlockRecovery) {
    let (projected, offsets) = project_blocks(source, tabs, breaks, interruptions, block_edits);
    let mut parser = Parser::new(&projected).into_offset_iter();
    let root = parse_blocks(source, &mut parser, &offsets);
    recover_tree(
        source,
        root,
        content,
        parser.reference_definitions(),
        &offsets,
    )
}

fn parse_blocks(
    source: &str,
    parser: &mut pulldown_cmark::OffsetIter<'_>,
    offsets: &[BlockOffset],
) -> Node {
    let mut stack = vec![Frame::new(None, 0..source.len())];
    let mut skipped_depth = 0;
    for (event, range) in parser {
        let range = original_offset(offsets, range.start)..original_offset(offsets, range.end);
        // Keep the native tree bounded even for generated input with enormous
        // container or delimiter depth. The enclosing source range survives.
        if skipped_depth > 0 {
            match event {
                Event::Start(_) => skipped_depth += 1,
                Event::End(_) => skipped_depth -= 1,
                _ => (),
            }
            continue;
        }
        if stack.last().is_some_and(|frame| frame.tight)
            && (block_event(&event) || matches!(event, Event::End(_)))
        {
            finish(&mut stack, source);
        }
        if matches!(
            stack.last().and_then(|frame| frame.tag.as_ref()),
            Some(Tag::Item)
        ) && !block_event(&event)
            && !matches!(event, Event::End(_))
        {
            let start = if matches!(event, Event::Text(_))
                && range.start > 0
                && source.as_bytes()[range.start - 1] == b'\\'
                && source
                    .as_bytes()
                    .get(range.start)
                    .is_some_and(u8::is_ascii_punctuation)
            {
                range.start - 1
            } else {
                range.start
            };
            let mut frame = Frame::new(Some(Tag::Paragraph), start..start);
            frame.tight = true;
            stack.push(frame);
        }
        let frame = stack.last_mut().unwrap();
        if frame.tight && !matches!(event, Event::SoftBreak | Event::HardBreak) {
            frame.range.end = range.end;
        }
        match event {
            Event::Start(_) if !block_event(&event) => {
                // The native inline scanner supplies the syntax. Retain only
                // the full range for tight-list paragraphs with no block event.
                skipped_depth = 1;
            }
            Event::Start(tag) => {
                if stack.len() < 128 {
                    stack.push(Frame::new(Some(tag), range));
                } else {
                    skipped_depth = 1;
                }
            }
            Event::End(_) => finish(&mut stack, source),
            Event::Rule => frame
                .children
                .push(Node::leaf(HorizontalRule, strip_lf(source, range))),
            Event::Text(_)
                if matches!(frame.tag, Some(Tag::CodeBlock(CodeBlockKind::Indented))) =>
            {
                let mut start = range.start;
                for part in source[range].split_inclusive('\n') {
                    let end = start + part.len();
                    // The event starts after the container prefix. Ignore quote
                    // markers there, but not literal `>` in the code itself.
                    let from = if let Some(content) = part.strip_suffix('\n')
                        && content.bytes().all(|b| matches!(b, b' ' | b'\t'))
                        && source[line_start(source, start)..start]
                            .bytes()
                            .all(|b| matches!(b, b' ' | b'\t' | b'>'))
                    {
                        end - 1
                    } else {
                        start
                    };
                    push_code(&mut frame.children, from..end);
                    start = end;
                }
            }
            _ => (),
        }
    }
    if stack.last().is_some_and(|frame| frame.tight) {
        finish(&mut stack, source);
    }
    stack.pop().unwrap().build(source)
}

#[derive(Default)]
struct BlockRecovery {
    marks: Vec<usize>,
    item_gaps: Vec<(usize, BlockEdit)>,
    reference_breaks: Vec<ReferenceBreak>,
}

fn recover_tree(
    source: &str,
    mut root: Node,
    content: BlockContent<'_>,
    definitions: &RefDefs<'_>,
    offsets: &[BlockOffset],
) -> (Node, BlockRecovery) {
    for (_, def) in definitions.iter() {
        let range =
            original_offset(offsets, def.span.start)..original_offset(offsets, def.span.end);
        let text = &source[range.clone()];
        let contexts = if text.contains('\n') && text.contains('>') {
            reference_contexts(source, &mut root, range.start)
        } else {
            Vec::new()
        };
        if let Some(mut definition) = reference_definition(source, range.clone(), &contexts) {
            let end = line_end(source, definition.range.end);
            definition.range.end = end;
            inject(&mut root, definition);
            if end + 1 < range.end {
                let start = skip_indent(source, prefix(source, end + 1, &contexts).pos);
                if start < range.end {
                    inject(&mut root, Node::leaf(Paragraph, start..range.end));
                }
            }
        }
    }
    let mut recovery = BlockRecovery::default();
    blocks(
        source,
        &mut root,
        &mut Vec::new(),
        &mut recovery,
        content,
        definitions,
        offsets,
    );
    (root, recovery)
}

// Pulldown consumes one *column* after every quote marker. Lezer retains
// tabs on an opening marker but consumes the *whole tab* on a continuing
// marker. Correct this for lists directly inside top-level quotes, where
// crossing the item indent can change which item owns an entire block. Use
// the first parse to avoid rewriting quote-like text in other block types.
fn quote_list_tabs(source: &str, root: &Node) -> Vec<(usize, usize)> {
    let mut tabs = Vec::new();
    for quote in root.children.iter().filter(|quote| {
        quote.kind == Blockquote
            && quote
                .children
                .iter()
                .any(|child| matches!(child.kind, BulletList | OrderedList))
    }) {
        let mut line = line_start(source, quote.range.start);
        let first_tab = tabs.len();
        let mut continues_with_tab = false;
        while line < quote.range.end {
            let marker = skip_indent(source, line);
            if column(source, line, marker) < 4
                && source.as_bytes().get(marker..marker + 2) == Some(b">\t")
            {
                let opening = marker == quote.range.start;
                continues_with_tab |= !opening;
                let from = marker + 1;
                let end = skip_indent(source, from);
                let mut col = column(source, line, from);
                for (offset, byte) in source.as_bytes()[from..end].iter().copied().enumerate() {
                    let next = advance_column(col, byte);
                    if byte == b'\t' {
                        let spaces = match offset {
                            // Pulldown will eat one space, so add it to the
                            // original tab width when Lezer leaves the tab.
                            0 if opening => next - col + 1,
                            0 => 1,
                            // Keep the original column widths after the quote.
                            _ => next - col,
                        };
                        tabs.push((from + offset, spaces));
                    }
                    col = next;
                }
            }
            line = line_end(source, line) + 1;
        }
        if !continues_with_tab {
            tabs.truncate(first_tab);
        }
    }
    tabs
}

struct BlockOffset {
    original: Range<usize>,
    projected: Range<usize>,
}

struct ReferenceBreak {
    line: usize,
    prefix_end: usize,
}

#[derive(Clone, Copy)]
enum BlockEdit {
    BlankLine(usize),
    RemoveBlankItemGap(usize),
    ExpandTab(usize),
    OrderedStart(usize),
    Html { len: usize, byte: u8 },
    HtmlContinuation(usize),
}

fn project_blocks(
    source: &str,
    tabs: &[(usize, usize)],
    breaks: &[ReferenceBreak],
    interruptions: &[ordered::Interruption],
    block_edits: &[(usize, BlockEdit)],
) -> (String, Vec<BlockOffset>) {
    let mut edits: Vec<_> = breaks
        .iter()
        .map(|b| (b.line, BlockEdit::BlankLine(b.prefix_end)))
        .chain(interruptions.iter().map(ordered::Interruption::edit))
        .chain(block_edits.iter().copied())
        .chain(
            tabs.iter()
                .map(|&(at, spaces)| (at, BlockEdit::ExpandTab(spaces))),
        )
        .collect();
    // If a line starts with an expanded tab, insert the blank line first.
    edits.sort_by_key(|&(at, _)| at);
    let mut text = String::with_capacity(source.len());
    let mut offsets = Vec::new();
    let mut start = 0;
    let mut removed_until = 0;
    for (at, edit) in edits {
        if at < removed_until || (at < start && matches!(edit, BlockEdit::ExpandTab(_))) {
            // Skip tabs in removed lines and expand a shared tab only once.
            continue;
        }
        text.push_str(&source[start..at]);
        let from = text.len();
        start = match edit {
            BlockEdit::BlankLine(prefix_end) => {
                text.push_str(&source[at..prefix_end]);
                text.push('\n');
                at
            }
            BlockEdit::RemoveBlankItemGap(end) => {
                removed_until = end;
                end
            }
            BlockEdit::ExpandTab(spaces) => {
                text.extend(std::iter::repeat_n(' ', spaces));
                at + 1
            }
            BlockEdit::OrderedStart(digits) => {
                // Pulldown tests the numerical value. Pad with zeros to
                // keep the marker width and all byte offsets unchanged.
                text.extend(std::iter::repeat_n('0', digits - 1));
                text.push('1');
                start = at + digits;
                continue;
            }
            BlockEdit::Html { len, byte } => {
                text.push(char::from(byte));
                if len == 1 {
                    start = at + 1;
                    continue;
                }
                at + len
            }
            BlockEdit::HtmlContinuation(padding) => {
                text.extend(std::iter::repeat_n(' ', padding));
                text.push('x');
                at
            }
        };
        offsets.push(BlockOffset {
            original: at..start,
            projected: from..text.len(),
        });
    }
    text.push_str(&source[start..]);
    (text, offsets)
}

fn original_offset(offsets: &[BlockOffset], pos: usize) -> usize {
    let i = offsets.partition_point(|offset| offset.projected.start <= pos);
    offsets[..i].last().map_or(pos, |offset| {
        if pos < offset.projected.end {
            offset.original.start
        } else {
            offset.original.end + pos - offset.projected.end
        }
    })
}

fn block_event(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Rule
            | Event::Start(
                Tag::Paragraph
                    | Tag::Heading { .. }
                    | Tag::BlockQuote(_)
                    | Tag::CodeBlock(_)
                    | Tag::HtmlBlock
                    | Tag::List(_)
                    | Tag::Item
            )
    )
}

struct Frame<'a> {
    tag: Option<Tag<'a>>,
    range: Range<usize>,
    children: Vec<Node>,
    tight: bool,
}

fn finish(stack: &mut Vec<Frame<'_>>, source: &str) {
    let node = stack.pop().unwrap().build(source);
    if !node.range.is_empty() {
        stack.last_mut().unwrap().children.push(node);
    }
}

impl<'a> Frame<'a> {
    fn new(tag: Option<Tag<'a>>, range: Range<usize>) -> Self {
        Self {
            tag,
            range,
            children: Vec::new(),
            tight: false,
        }
    }

    fn build(mut self, source: &str) -> Node {
        let mut range = self.range;
        let kind = match self.tag {
            None => Document,
            Some(Tag::Paragraph) => {
                if self.tight {
                    range.end = line_end(source, range.end);
                } else {
                    range = strip_lf(source, range);
                }
                Paragraph
            }
            Some(Tag::Heading { level, .. }) => {
                range = strip_lf(source, range);
                let text = &source[range.clone()];
                let opening = text.bytes().take_while(|&b| b == b'#').count();
                let atx = opening > 0
                    && opening <= 6
                    && text
                        .as_bytes()
                        .get(opening)
                        .is_none_or(|b| matches!(b, b' ' | b'\t'));
                if atx {
                    self.children.insert(
                        0,
                        Node::leaf(HeaderMark, range.start..range.start + opening),
                    );
                    let last = skip_space_back(source, range.start + opening, range.end);
                    let start = source.as_bytes()[range.start + opening..last]
                        .iter()
                        .rposition(|&b| b != b'#')
                        .map_or(range.start + opening, |i| range.start + opening + i + 1);
                    if start < last
                        && start > range.start + opening
                        && matches!(source.as_bytes()[start - 1], b' ' | b'\t')
                    {
                        self.children.push(Node::leaf(HeaderMark, start..last));
                    }
                    match level {
                        HeadingLevel::H1 => ATXHeading1,
                        HeadingLevel::H2 => ATXHeading2,
                        HeadingLevel::H3 => ATXHeading3,
                        HeadingLevel::H4 => ATXHeading4,
                        HeadingLevel::H5 => ATXHeading5,
                        HeadingLevel::H6 => ATXHeading6,
                    }
                } else {
                    let last = line_start(source, range.end);
                    let mark = source.as_bytes()[last..range.end]
                        .iter()
                        .position(|&b| matches!(b, b'=' | b'-'))
                        .map_or(range.end, |i| last + i);
                    let end = skip_space_back(source, mark, range.end);
                    if mark < end {
                        self.children.push(Node::leaf(HeaderMark, mark..end));
                    }
                    if level == HeadingLevel::H1 {
                        SetextHeading1
                    } else {
                        SetextHeading2
                    }
                }
            }
            Some(Tag::BlockQuote(_)) => {
                range = strip_lf(source, range);
                Blockquote
            }
            Some(Tag::List(start)) => {
                range = container_range(source, range, &self.children);
                if let Some(last) = self.children.last() {
                    range.end = last.range.end;
                }
                if start.is_some() {
                    OrderedList
                } else {
                    BulletList
                }
            }
            Some(Tag::Item) => {
                range = container_range(source, range, &self.children);
                let start = skip_indent(source, range.start).min(range.end);
                let len = if source.as_bytes().get(start).is_some_and(u8::is_ascii_digit) {
                    source[start..range.end]
                        .bytes()
                        .take_while(u8::is_ascii_digit)
                        .count()
                        + 1
                } else {
                    1
                };
                if start < range.end {
                    self.children
                        .insert(0, Node::leaf(ListMark, start..(start + len).min(range.end)));
                }
                ListItem
            }
            Some(Tag::CodeBlock(CodeBlockKind::Fenced(_))) => FencedCode,
            Some(Tag::CodeBlock(CodeBlockKind::Indented)) => {
                range = strip_lf(source, range);
                if let Some(last) = self.children.last_mut() {
                    last.range.end = last.range.end.min(range.end);
                }
                CodeBlock
            }
            Some(Tag::HtmlBlock) => {
                let content = &source[range.clone()];
                if !unterminated_html(content) {
                    range = strip_lf(source, range);
                }
                if content.starts_with("<!--") {
                    CommentBlock
                } else if content.starts_with("<?") {
                    ProcessingInstructionBlock
                } else {
                    HTMLBlock
                }
            }
            Some(_) => Paragraph,
        };
        Node::new(kind, range, self.children)
    }
}

fn unterminated_html(source: &str) -> bool {
    if source.starts_with("<!--") {
        !source.contains("-->")
    } else if source.starts_with("<?") {
        !source.contains("?>")
    } else if source.starts_with("<![CDATA[") {
        !source.contains("]]>")
    } else if source
        .strip_prefix("<!")
        .and_then(|s| s.as_bytes().first())
        .is_some_and(u8::is_ascii_uppercase)
    {
        !source.contains('>')
    } else {
        html::raw_text_opener(&source[..line_end(source, 0)]).is_some()
            && !["script", "pre", "style", "textarea"].iter().any(|tag| {
                let close = format!("</{tag}>");
                source
                    .as_bytes()
                    .windows(close.len())
                    .any(|token| token.eq_ignore_ascii_case(close.as_bytes()))
            })
    }
}

fn container_range(source: &str, mut range: Range<usize>, children: &[Node]) -> Range<usize> {
    range = strip_lf(source, range);
    while let Some((line, _)) = source[range.clone()]
        .rsplit_once('\n')
        .filter(|(_, tail)| tail.bytes().all(|b| matches!(b, b' ' | b'\t')))
    {
        range.end = range.start + line.len();
    }
    if let Some(last) = children.last().filter(|child| child.kind != FencedCode) {
        range.end = range.end.max(last.range.end);
    }
    range
}

fn strip_lf(source: &str, mut range: Range<usize>) -> Range<usize> {
    if source[range.clone()].ends_with('\n') {
        range.end -= 1;
    }
    range
}

pub(super) fn line_start(source: &str, position: usize) -> usize {
    source[..position].rfind('\n').map_or(0, |i| i + 1)
}

pub(super) fn line_end(source: &str, position: usize) -> usize {
    source[position..]
        .find('\n')
        .map_or(source.len(), |i| position + i)
}

fn skip_indent(source: &str, start: usize) -> usize {
    start
        + source.as_bytes()[start..]
            .iter()
            .take_while(|&&b| matches!(b, b' ' | b'\t'))
            .count()
}

fn skip_space_back(source: &str, start: usize, end: usize) -> usize {
    end - source.as_bytes()[start..end]
        .iter()
        .rev()
        .take_while(|&&b| matches!(b, b' ' | b'\t' | b'\r'))
        .count()
}

fn push_code(nodes: &mut Vec<Node>, range: Range<usize>) {
    if range.is_empty() {
        return;
    }
    if let Some(last) = nodes
        .last_mut()
        .filter(|last| last.kind == CodeText && last.range.end == range.start)
    {
        last.range.end = range.end;
    } else {
        nodes.push(Node::leaf(CodeText, range));
    }
}

fn inject(parent: &mut Node, node: Node) {
    let start = node.range.start;
    let i = parent
        .children
        .partition_point(|child| child.range.end <= start);
    if let Some(child) = parent
        .children
        .get_mut(i)
        .filter(|child| child.range.start <= start && child.range.end >= node.range.end)
    {
        if child.range == node.range && !(child.kind == Blockquote && node.kind == QuoteMark) {
            return;
        }
        inject(child, node);
    } else if parent
        .children
        .get(i)
        .is_none_or(|child| node.range.end <= child.range.start)
    {
        parent.children.insert(i, node);
    }
}

#[derive(Clone, Copy)]
enum Context {
    Quote(usize),
    Item {
        marker: usize,
        marker_end: usize,
        width: usize,
    },
}

struct Prefix {
    pos: usize,
    // The base can fall inside a tab, while pos points past that byte.
    indent: usize,
    quote: Option<usize>,
    // Block gap recovery requires all prefixes to match without ambiguity
    // from tabs under CommonMark's indentation rules.
    complete: bool,
    // End of the matched prefix before the first missing container.
    unmatched: Option<usize>,
}

fn advance_column(col: usize, byte: u8) -> usize {
    if byte == b'\t' {
        col + 4 - col % 4
    } else {
        col + 1
    }
}

pub(super) fn column(source: &str, line: usize, to: usize) -> usize {
    source.as_bytes()[line..to]
        .iter()
        .copied()
        .fold(0, advance_column)
}

fn prefix(source: &str, line: usize, contexts: &[Context]) -> Prefix {
    scan_prefix(source, line, contexts, None)
}

fn scan_prefix(
    source: &str,
    line: usize,
    contexts: &[Context],
    blank_end: Option<usize>,
) -> Prefix {
    let mut pos = line;
    let mut indent = 0;
    let mut quote = None;
    let mut complete = true;
    let mut unmatched = None;
    for context in contexts {
        match *context {
            Context::Quote(start) => {
                let next = skip_indent(source, pos);
                // Lezer accepts the next marker at any indent when it
                // continues a quote that is already open.
                if source.as_bytes().get(next) != Some(&b'>') {
                    return Prefix {
                        pos,
                        indent,
                        quote: None,
                        complete: false,
                        unmatched: unmatched.or(Some(pos)),
                    };
                }
                quote = Some(next);
                pos = next + 1;
                match source.as_bytes().get(pos) {
                    Some(b' ') => pos += 1,
                    // A quote opener consumes only a literal space. A
                    // continuing quote consumes one space or tab byte.
                    Some(b'\t') if next != start => {
                        complete &= column(source, line, pos) % 4 == 3;
                        pos += 1;
                    }
                    _ => (),
                }
                indent = column(source, line, pos);
            }
            Context::Item {
                marker,
                marker_end,
                width,
            } => {
                let target = indent + width;
                let base_pos = pos;
                if marker >= pos && marker <= skip_indent(source, pos) {
                    pos = marker_end;
                }
                let mut at = column(source, line, pos);
                while at < target {
                    let Some(&b @ (b' ' | b'\t')) = source.as_bytes().get(pos) else {
                        break;
                    };
                    at = advance_column(at, b);
                    pos += 1;
                }
                if at < target && blank_end == Some(pos) {
                    // The pin accepts a whitespace-only list continuation
                    // without the full item indent. Remember the target so
                    // the block-only projection can supply missing columns.
                    indent = target;
                } else {
                    indent = at.min(target);
                    complete &= at == target;
                    if at < target {
                        unmatched.get_or_insert(base_pos);
                    }
                }
                quote = None;
            }
        }
    }
    Prefix {
        pos,
        indent,
        quote,
        complete,
        unmatched,
    }
}

fn container_context(source: &str, node: &mut Node, contexts: &[Context]) -> Option<Context> {
    match node.kind {
        Blockquote => Some(Context::Quote(node.range.start)),
        ListItem => list_item_context(source, node, contexts),
        _ => None,
    }
}

fn reference_contexts(source: &str, mut node: &mut Node, start: usize) -> Vec<Context> {
    let mut contexts = Vec::new();
    loop {
        if let Some(context) = container_context(source, node, &contexts) {
            contexts.push(context);
        }
        let i = node
            .children
            .partition_point(|child| child.range.end <= start);
        let Some(child) = node
            .children
            .get_mut(i)
            .filter(|child| child.range.contains(&start))
        else {
            return contexts;
        };
        node = child;
    }
}

fn reference_definition(source: &str, range: Range<usize>, contexts: &[Context]) -> Option<Node> {
    // Pulldown reports the span in the original text, including quote prefixes
    // on continuation lines. Lezer parses the definition after blanking the
    // prefixes. Leave literal `>` in the definition's content alone.
    if !contexts
        .iter()
        .any(|context| matches!(context, Context::Quote(_)))
    {
        return inline::definition(source, range);
    }
    let mut text = source.as_bytes()[range.clone()].to_vec();
    let mut line = line_end(source, range.start) + 1;
    while line < range.end {
        let end = prefix(source, line, contexts).pos.min(range.end);
        text[line - range.start..end - range.start].fill(b' ');
        line = line_end(source, line) + 1;
    }
    let text = std::str::from_utf8(&text).expect("container prefixes are ASCII");
    let mut node = inline::definition(text, 0..text.len())?;
    node.shift(range.start as isize);
    Some(node)
}

/// Pulldown consumes all definitions but stores only the first span per label.
/// Recover duplicates with a label and destination on the same line. A title
/// can occupy the next line if it has the full quote and list prefix.
fn recover_references(
    source: &str,
    node: &mut Node,
    contexts: &[Context],
    definitions: &RefDefs,
    offsets: &[BlockOffset],
) {
    if definitions.iter().next().is_none() {
        return;
    }
    let mut recovered = Vec::new();
    let mut start = node.range.start;
    for range in node
        .children
        .iter()
        .map(|child| child.range.clone())
        .chain(std::iter::once(node.range.end..node.range.end))
    {
        if start < range.start && source[start..range.start].contains('[') {
            let len = recovered.len();
            if !reference_gap(
                source,
                start..range.start,
                contexts,
                definitions,
                offsets,
                &mut recovered,
            ) {
                recovered.truncate(len);
            }
        }
        start = start.max(range.end);
    }
    if !recovered.is_empty() {
        node.children.extend(recovered);
        node.children.sort_by_key(|child| child.range.start);
    }
}

fn reference_gap(
    source: &str,
    gap: Range<usize>,
    contexts: &[Context],
    definitions: &RefDefs,
    offsets: &[BlockOffset],
    recovered: &mut Vec<Node>,
) -> bool {
    let mut line = line_start(source, gap.start);
    while line < gap.end {
        let mut end = line_end(source, line);
        if end > gap.end {
            break;
        }
        let base = prefix(source, line, contexts);
        let start = skip_indent(source, base.pos);
        if start >= gap.start && start < end {
            if !base.complete
                || source.as_bytes()[start] != b'['
                || column(source, line, start) - base.indent >= 4
            {
                return false;
            }
            let parser = Parser::new(&source[start..end]);
            let Some((label, def)) = parser.reference_definitions().iter().next() else {
                return false;
            };
            if !definitions
                .get(label)
                .is_some_and(|first| original_offset(offsets, first.span.start) < start)
            {
                return false;
            }
            let Some(mut node) = inline::definition(source, start..start + def.span.end) else {
                return false;
            };
            if skip_indent(source, node.range.end) != end {
                return false;
            }
            node.range.end = end;
            if let Some(with_title) =
                reference_with_next_line_title(source, start, end + 1, gap.end, contexts)
            {
                end = with_title.range.end;
                node = with_title;
            }
            recovered.push(node);
        }
        line = end + 1;
    }
    // Commit the gap only if every nonblank line was part of a definition.
    // A line that looks like a definition can be inside a multiline title.
    true
}

fn reference_with_next_line_title(
    source: &str,
    start: usize,
    line: usize,
    limit: usize,
    contexts: &[Context],
) -> Option<Node> {
    if line >= limit {
        return None;
    }
    let end = line_end(source, line);
    if end > limit {
        return None;
    }
    let base = prefix(source, line, contexts);
    let title_start = skip_indent(source, base.pos);
    if !base.complete
        || title_start >= end
        || !matches!(source.as_bytes()[title_start], b'\'' | b'"' | b'(')
    {
        return None;
    }
    // Reuse the definition parser, which blanks quote markers without changing
    // byte offsets. The title must fill this line, not start on the first line.
    let mut node = reference_definition(source, start..end, contexts)?;
    let title = node.children.last()?;
    if title.kind != LinkTitle
        || title.range.start != title_start
        || skip_indent(source, title.range.end) != end
    {
        return None;
    }
    node.range.end = end;
    Some(node)
}

// Pulldown rejects an open parenthesis in a bare reference destination.
// Lezer accepts it at the end of the destination, even without a closing `)`.
fn recover_unclosed_reference(
    source: &str,
    mut paragraph: Node,
    contexts: &[Context],
    children: &mut Vec<Node>,
) {
    let mut recovered = false;
    while source.as_bytes().get(paragraph.range.start) == Some(&b'[') {
        let start = paragraph.range.start;
        let end = line_end(source, start).min(paragraph.range.end);
        let range = start..end;
        let definition = if recovered {
            inline::definition(source, range)
        } else {
            inline::definition_with_unclosed_destination(source, range)
        };
        let Some(mut definition) =
            definition.filter(|node| skip_indent(source, node.range.end) == end)
        else {
            break;
        };
        definition.range.end = end;
        if let Some(with_title) =
            reference_with_next_line_title(source, start, end + 1, paragraph.range.end, contexts)
        {
            definition = with_title;
        }
        let end = definition.range.end;
        children.push(definition);
        if end >= paragraph.range.end {
            return;
        }
        let line = end + 1;
        let base = prefix(source, line, contexts);
        paragraph.range.start = skip_indent(source, base.pos).min(paragraph.range.end);
        recovered = true;
        if !base.complete
            || paragraph.range.is_empty()
            || column(source, line, paragraph.range.start) - base.indent >= 4
        {
            break;
        }
    }
    if !paragraph.range.is_empty() {
        if recovered {
            paragraph
                .children
                .retain(|child| child.range.start >= paragraph.range.start);
        }
        children.push(paragraph);
    }
}

// Lezer ends type 6 and 7 HTML blocks at a blank source line, not at a
// line that is blank only after its quote prefix. Join the blocks that
// pulldown split there, without splitting a lazy continuation outside the
// quote. This does not change recognition of HTML openers.
fn extend_quoted_html(source: &str, container: &mut Node, contexts: &[Context]) {
    if !contexts.iter().any(|c| matches!(c, Context::Quote(_)))
        || !container
            .children
            .iter()
            .any(|child| child.kind == HTMLBlock)
    {
        return;
    }
    let mut children = std::mem::take(&mut container.children).into_iter();
    container.children = Vec::with_capacity(children.len());
    let mut rejected_until = 0;
    while let Some(mut child) = children.next() {
        if child.kind == HTMLBlock
            && child.range.end >= rejected_until
            && html::blank_terminated_opener(
                &source[child.range.start..line_end(source, child.range.start)],
            )
            && let Some(end) =
                quoted_html_end(source, child.range.end, container.range.end, contexts)
        {
            let following = children.as_slice();
            let count = following.partition_point(|node| node.range.start < end);
            if following[..count]
                .last()
                .is_some_and(|node| node.range.end > end)
            {
                // Other HTML blocks in this run would reach the same split.
                rejected_until = end;
            } else {
                child.range.end = end;
                if count > 0 {
                    children.nth(count - 1);
                }
            }
        }
        container.children.push(child);
    }
}

fn quoted_html_end(source: &str, end: usize, limit: usize, contexts: &[Context]) -> Option<usize> {
    let mut line = match source.as_bytes().get(end) {
        Some(b'\n') => end + 1,
        // Pulldown can stop after consuming the quote prefix but before
        // consuming the rest of the indentation on a blank line.
        Some(b' ' | b'\t') => line_start(source, end),
        _ => return None,
    };
    let mut last = end;
    while line < limit {
        let next = line_end(source, line);
        let base = prefix(source, line, contexts);
        if next > limit || !base.complete || (last == end && skip_indent(source, base.pos) != next)
        {
            break;
        }
        last = next;
        line = next + 1;
    }
    (last > end).then_some(last)
}

fn blocks(
    source: &str,
    node: &mut Node,
    contexts: &mut Vec<Context>,
    recovery: &mut BlockRecovery,
    content: BlockContent<'_>,
    definitions: &RefDefs,
    offsets: &[BlockOffset],
) {
    let context = container_context(source, node, contexts);
    if let Some(context) = context {
        contexts.push(context);
        if node.kind == Blockquote {
            let mut line = line_start(source, node.range.start);
            while line < node.range.end {
                if let Some(mark) = prefix(source, line, contexts)
                    .quote
                    .filter(|&mark| node.range.contains(&mark))
                {
                    recovery.marks.push(mark);
                }
                line = line_end(source, line) + 1;
            }
        }
    }
    if matches!(node.kind, Blockquote | ListItem) {
        extend_quoted_html(source, node, contexts);
        if context.is_some() {
            recover_blank_code_opener(source, content.original, node, contexts);
        }
    }
    if matches!(node.kind, Document | Blockquote | ListItem) {
        recover_references(source, node, contexts, definitions, offsets);
        let candidate = |child: &Node| {
            child.kind == Paragraph && source.as_bytes().get(child.range.start) == Some(&b'[')
        };
        if node.children.iter().any(candidate) {
            let original = std::mem::take(&mut node.children);
            node.children = Vec::with_capacity(original.len());
            for child in original {
                if candidate(&child) {
                    recover_unclosed_reference(source, child, contexts, &mut node.children);
                } else {
                    node.children.push(child);
                }
            }
        }
        if !contexts.is_empty() {
            for pair in node.children.windows(2) {
                let (reference, following) = (&pair[0], &pair[1]);
                let line = reference.range.end + 1;
                if reference.kind == LinkReference
                    && matches!(
                        following.kind,
                        Paragraph | LinkReference | SetextHeading1 | SetextHeading2
                    )
                    && line == line_start(source, following.range.start)
                    && let Some(prefix_end) = prefix(source, line, contexts).unmatched
                {
                    // Lezer starts a new leaf after a definition. Pulldown
                    // accepts this line as lazy text and can turn it into a
                    // Setext heading. Insert a virtual blank line with just
                    // the surviving prefix to restart block parsing there.
                    recovery
                        .reference_breaks
                        .push(ReferenceBreak { line, prefix_end });
                }
            }
        }
    }
    if node.kind == FencedCode {
        fenced(source, node, contexts);
    } else if matches!(
        node.kind,
        HTMLBlock | CommentBlock | ProcessingInstructionBlock
    ) && (!contexts.is_empty() || node.range.end < source.len())
    {
        node.range = strip_lf(source, node.range.clone());
    }
    if content.tables
        && node.children.iter().any(|child| {
            matches!(child.kind, Paragraph | SetextHeading1 | SetextHeading2)
                && source[child.range.clone()].contains('|')
        })
    {
        node.children = std::mem::take(&mut node.children)
            .into_iter()
            .flat_map(|child| {
                // Find rows in the projection. Only literal spaces and tabs pad cells.
                let (before, after) = table::convert(source, content.original, child, |line| {
                    let base = prefix(source, line, contexts).pos;
                    (base, skip_indent(source, base))
                });
                before.into_iter().chain(std::iter::once(after))
            })
            .collect();
    }
    for child in &mut node.children {
        blocks(
            source,
            child,
            contexts,
            recovery,
            content,
            definitions,
            offsets,
        );
    }
    if node.kind == ListItem && context.is_some() {
        blank_item_gap(source, node, contexts, &mut recovery.item_gaps);
    }
    if let Some(last) = node.children.last() {
        node.range.end = node.range.end.max(last.range.end);
    }
    if matches!(node.kind, OrderedList | BulletList)
        && let Some(first) = node.children.first()
    {
        node.range.start = first.range.start;
    }
    if context.is_some() {
        contexts.pop();
    }
}

fn list_item_context(source: &str, node: &mut Node, contexts: &[Context]) -> Option<Context> {
    let line = line_start(source, node.range.start);
    let base = prefix(source, line, contexts);
    let limit = node
        .children
        .get(1)
        .map_or(node.range.end, |child| child.range.start);
    let mark = node.children.first_mut().filter(|n| n.kind == ListMark)?;
    // The event offset can start inside the container prefix: pulldown
    // subtracts an indent in columns even when part of it is a tab. Find the
    // marker from the actual source prefix instead of scanning that offset.
    let start = skip_indent(source, base.pos);
    if start >= node.range.start && start < limit {
        let end = match source.as_bytes()[start] {
            b'-' | b'+' | b'*' => Some(start + 1),
            b'0'..=b'9' => {
                let digits = source.as_bytes()[start..limit]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                (digits <= 9 && matches!(source.as_bytes().get(start + digits), Some(b'.' | b')')))
                    .then_some(start + digits + 1)
            }
            _ => None,
        };
        if let Some(end) = end.filter(|&end| {
            end <= limit
                && source
                    .as_bytes()
                    .get(end)
                    .is_none_or(|b| matches!(b, b' ' | b'\t' | b'\n'))
        }) {
            node.range.start = base.pos;
            mark.range = start..end;
        }
    }
    Some(item_context(source, &mark.range, line, base.indent))
}

fn item_context(source: &str, mark: &Range<usize>, line: usize, indent: usize) -> Context {
    let after = skip_indent(source, mark.end);
    let end_col = column(source, line, mark.end);
    let after_col = column(source, line, after);
    let blank = source.as_bytes().get(after).is_none_or(|&b| b == b'\n');
    let content_col = if after_col - end_col > 4 || blank {
        end_col + 1
    } else {
        after_col
    };
    Context::Item {
        marker: mark.start,
        marker_end: mark.end,
        width: content_col.saturating_sub(indent),
    }
}

// Lezer skips blank lines before parsing blocks, but does not repeat that
// check just after opening a quote or list item. It can start indented code
// on the opening line even if only whitespace remains after the marker.
fn recover_blank_code_opener(source: &str, original: &str, node: &mut Node, contexts: &[Context]) {
    let line = line_start(source, node.range.start);
    let end = line_end(source, line);
    let index = usize::from(node.kind == ListItem); // Keep the ListMark first.
    if end > node.range.end
        || node
            .children
            .get(index)
            .is_some_and(|child| child.range.start <= end)
    {
        return;
    }
    let base = prefix(source, line, contexts);
    if base.unmatched.is_some() || skip_indent(source, base.pos) != end {
        return;
    }
    // A new quote consumes only a literal space, not a stored CR or LF
    // that the block projection replaced with a space.
    let stored_break = base
        .quote
        .is_some_and(|mark| matches!(original.as_bytes().get(mark + 1), Some(b'\r' | b'\n')));
    let indent = base.indent + 4 - usize::from(stored_break);
    let mut col = 0;
    let Some(start) = source[line..end]
        .bytes()
        .position(|byte| {
            col = advance_column(col, byte);
            col >= indent
        })
        .map(|at| line + at + 1)
    else {
        return;
    };

    // Even exactly four columns of indent produce a zero-length CodeText.
    let mut code = Node::new(
        CodeBlock,
        start..end,
        vec![Node::leaf(CodeText, start..end)],
    );
    if let Some(next) = node
        .children
        .get(index)
        .filter(|next| next.kind == CodeBlock)
    {
        let next_line = line_start(source, next.range.start);
        let next_base = prefix(source, next_line, contexts);
        if next_base.unmatched.is_none()
            && column(source, next_line, skip_indent(source, next_base.pos)) >= indent
            && blank_code_lines(source, end + 1, next_line, contexts)
        {
            // The blank opener belongs to the following code block. Only
            // include the intervening line breaks, not padding or quote marks.
            for (at, _) in source[end..next_line].match_indices('\n') {
                push_code(&mut code.children, end + at..end + at + 1);
            }
            let next = &mut node.children[index];
            code.range.end = next.range.end;
            code.children.append(&mut next.children);
            *next = code;
            return;
        }
    }
    node.children.insert(index, code);
}

// Pulldown closes a marker-only item on the next blank line. Lezer can
// keep the item open. If the next nonblank line reaches the item indent,
// hide the gap and let block parsing classify that line inside the item.
// The original gap still supplies any code line breaks or quote marks.
fn blank_item_gap(
    source: &str,
    item: &Node,
    contexts: &[Context],
    edits: &mut Vec<(usize, BlockEdit)>,
) {
    let Some((mark, children)) = item.children.split_first() else {
        return;
    };
    let line = line_start(source, mark.range.start);
    let end = line_end(source, line);
    if mark.kind != ListMark || skip_indent(source, mark.range.end) != end {
        return;
    }
    let has_code_opener = match children {
        [] => false,
        [opener] if opener.kind == CodeBlock && opener.range.end == end => true,
        _ => return, // Pulldown already gave the item a continuation.
    };
    let opener = scan_prefix(source, line, contexts, Some(end));
    // Lezer counts columns for the opening indent but compares them with
    // the line length. Bullets use >=; ordered items use ==.
    let blank_first_line = if source.as_bytes()[mark.range.start].is_ascii_digit() {
        opener.indent == end - line
    } else {
        opener.indent >= end - line
    };
    if opener.unmatched.is_some() || (blank_first_line && !has_code_opener) {
        return;
    }
    let gap = end + 1;
    let mut next = gap;
    while next < source.len() {
        let end = line_end(source, next);
        let base = scan_prefix(source, next, contexts, Some(end));
        if base.unmatched.is_some() {
            return;
        }
        let start = skip_indent(source, base.pos);
        if start < end {
            let indent = column(source, next, start);
            if indent < base.indent + 4
                && (blank_first_line || (has_code_opener && indent >= opener.indent + 4))
            {
                // A blank item can close before the code opener is added.
                // Also, Lezer uses the opening absolute indent to continue
                // code. A shifted quote prefix can make that line look like
                // prose to Pulldown even after the gap is removed.
                return;
            }
            if next > gap {
                edits.push((gap, BlockEdit::RemoveBlankItemGap(next)));
                // A tab split by the item indent can make Pulldown report
                // a nested list marker on the preceding line. Expand it
                // for the block parse; preserve the original tab in ranges.
                if column(source, next, base.pos) > base.indent {
                    let tab = base.pos - 1;
                    let col = column(source, next, tab);
                    edits.push((tab, BlockEdit::ExpandTab(4 - col % 4)));
                }
            }
            return;
        }
        next = end + 1;
    }
}

fn blank_code_lines(source: &str, mut line: usize, limit: usize, contexts: &[Context]) -> bool {
    while line < limit {
        let end = line_end(source, line);
        let base = scan_prefix(source, line, contexts, Some(end));
        if base.unmatched.is_some() || skip_indent(source, base.pos) != end {
            return false;
        }
        line = end + 1;
    }
    true
}

fn fenced(source: &str, node: &mut Node, contexts: &[Context]) {
    let start = node.range.start;
    let fence = source.as_bytes()[start];
    let width = source[start..].bytes().take_while(|&b| b == fence).count();
    let open_end = line_end(source, start);
    let info_start = skip_indent(source, start + width).min(open_end);
    let info_end = skip_space_back(source, info_start, open_end);
    node.children
        .push(Node::leaf(CodeMark, start..start + width));
    if info_start < info_end {
        node.children
            .push(Node::leaf(CodeInfo, info_start..info_end));
    }
    let mut line = open_end + 1;
    let mut first = true;
    while line < node.range.end {
        let base = prefix(source, line, contexts);
        let end = line_end(source, base.pos).min(node.range.end);
        let mark = skip_indent(source, base.pos).min(end);
        let run = source.as_bytes()[mark..end]
            .iter()
            .take_while(|&&b| b == fence)
            .count();
        let is_close = run >= width
            && column(source, line, mark) - base.indent < 4
            && skip_indent(source, mark + run) == end;
        if is_close {
            if !first && node.children.last().is_none_or(|n| n.kind != CodeText) {
                push_code(&mut node.children, line - 1..line);
            }
            node.children.push(Node::leaf(CodeMark, mark..mark + run));
            node.range.end = end;
            return;
        }
        if !first {
            push_code(&mut node.children, line - 1..line);
        }
        push_code(&mut node.children, base.pos..end);
        line = end + 1;
        first = false;
    }
    if node.range.end < source.len()
        || contexts
            .iter()
            .any(|context| matches!(context, Context::Quote(_)))
    {
        node.range = strip_lf(source, node.range.clone());
    } else if !first && source[..node.range.end].ends_with('\n') {
        push_code(&mut node.children, node.range.end - 1..node.range.end);
    }
    if node.range.end < open_end {
        node.range.end = open_end;
    }
}
