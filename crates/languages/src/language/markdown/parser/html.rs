//! Pinned HTML block rules that differ from Pulldown's block scanner.

use std::sync::LazyLock;

use regex::Regex;

use super::{
    BlockEdit, Context, Node, column, item_context, line_end, line_start, prefix, scan_prefix,
    skip_indent,
};
use crate::language::markdown::{ECMASCRIPT_WHITESPACE, MarkdownNodeKind::*, js_space};

pub(super) type Edits = Vec<(usize, BlockEdit)>;

pub(super) fn edits(source: &str, original: &str, root: &Node) -> Edits {
    let mut edits = Edits::new();
    if source.contains('<') {
        let mut scan = Scan {
            source,
            original,
            edits: &mut edits,
            covered_until: 0,
        };
        scan.visit(root, &mut Vec::new());
    }
    edits
}

struct Scan<'a> {
    // Only projected LF bytes end lines. The original line distinguishes
    // content CR and LF from spaces without changing other block rules.
    source: &'a str,
    original: &'a str,
    edits: &'a mut Edits,
    // An earlier block can cover leaves Pulldown split off at a content CR.
    // Skip those starts so projected edits never overlap.
    covered_until: usize,
}

impl Scan<'_> {
    fn visit(&mut self, node: &Node, contexts: &mut Vec<Context>) {
        if node.range.end <= self.covered_until {
            return;
        }
        let context = match node.kind {
            Blockquote => Some(Context::Quote(node.range.start)),
            ListItem => node
                .children
                .first()
                .filter(|mark| mark.kind == ListMark)
                .map(|mark| {
                    let line = line_start(self.source, mark.range.start);
                    item_context(
                        self.source,
                        &mark.range,
                        line,
                        prefix(self.source, line, contexts).indent,
                    )
                }),
            Document | BulletList | OrderedList => None,
            HTMLBlock | Paragraph | SetextHeading1 | SetextHeading2 | Table => {
                self.leaf(node, contexts);
                return;
            }
            _ => return,
        };
        if let Some(context) = context {
            contexts.push(context);
        }
        for child in &node.children {
            self.visit(child, contexts);
        }
        if context.is_some() {
            contexts.pop();
        }
    }

    fn leaf(&mut self, node: &Node, contexts: &[Context]) {
        if !self.source[node.range.clone()].contains('<') {
            return;
        }
        let start = node.range.start;
        let end = line_end(self.source, start);
        if start >= self.covered_until && self.opener(start, end, true, contexts) {
            return;
        }
        if node.kind == HTMLBlock {
            let line = &self.original[start..end];
            if start >= self.covered_until
                && line.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic)
                && line.trim_end_matches(js_space).ends_with("/>")
            {
                // A custom self-closing tag is inline. Hide the angle bracket
                // from Pulldown's block tokenizer, not the inline scanner.
                self.edits
                    .push((start, BlockEdit::Replace { len: 1, byte: b'!' }));
            }
            return;
        }
        let mut line = (end + 1).max(self.covered_until);
        while line < node.range.end {
            let end = line_end(self.source, line);
            let base = prefix(self.source, line, contexts);
            let start = skip_indent(self.source, base.pos);
            // A known block tag or a raw-text opener can interrupt prose.
            // A tag-only opener cannot.
            if base.complete
                && column(self.source, line, start) - base.indent < 4
                && self.opener(start, end, false, contexts)
            {
                line = (end + 1).max(self.covered_until);
            } else {
                line = end + 1;
            }
        }
    }

    fn opener(
        &mut self,
        start: usize,
        end: usize,
        at_block_start: bool,
        contexts: &[Context],
    ) -> bool {
        let line = &self.original[start..end];
        if !line.starts_with('<') {
            return false;
        }
        if let Some(delimiter) = raw_text_opener(line) {
            self.delimiter(start, line, delimiter);
            return true;
        }
        if let Some(delimiter) = block_tag_opener(line) {
            self.delimiter(start, line, delimiter);
        } else if at_block_start && tag_only_opener(line) {
            // Pulldown does not accept underscores in tag names or all
            // ECMAScript whitespace accepted by the tag-only pattern.
            let name = 1 + usize::from(line.starts_with("</"));
            for (at, _) in line[name..]
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                .enumerate()
                .filter(|&(_, b)| b == b'_')
            {
                self.edits
                    .push((start + name + at, BlockEdit::Replace { len: 1, byte: b'-' }));
            }
            for (at, ch) in line.char_indices() {
                self.space(start + at, ch);
            }
        } else {
            return false;
        }
        if !std::ptr::eq(self.source, self.original) {
            self.continuations(end + 1, contexts);
        }
        true
    }

    fn delimiter(&mut self, start: usize, line: &str, end: usize) {
        if let Some(ch) = line[..end].chars().next_back() {
            self.space(start + end - ch.len_utf8(), ch);
        }
    }

    fn space(&mut self, at: usize, ch: char) {
        // Content CR and LF already project to one space.
        if js_space(ch) && !matches!(ch, ' ' | '\t' | '\r' | '\n') {
            self.edits.push((
                at,
                BlockEdit::Replace {
                    len: ch.len_utf8(),
                    byte: b' ',
                },
            ));
        }
    }

    fn continuations(&mut self, mut line: usize, contexts: &[Context]) {
        while line < self.source.len() {
            let end = line_end(self.source, line);
            let original = &self.original[line..end];
            if html_blank(original) {
                break;
            }
            let content_break = original.contains(['\r', '\n']);
            let base = scan_prefix(
                self.source,
                line,
                contexts,
                content_break.then_some(end),
                None,
            );
            if !base.complete {
                break;
            }
            if content_break && skip_indent(self.source, base.pos) == end {
                // Keep Pulldown inside the block without adding source content
                // to the result. Supply the item indent if Lezer let a
                // whitespace-only line continue without it.
                let padding = base.indent.saturating_sub(column(self.source, line, end));
                self.edits.push((end, BlockEdit::HtmlContinuation(padding)));
            }
            line = end + 1;
        }
        self.covered_until = line;
    }
}

fn html_blank(line: &str) -> bool {
    // On a stored input Lezer also interprets a chunk equal to LF as empty.
    line == "\n" || line.bytes().all(|b| matches!(b, b' ' | b'\t'))
}

pub(super) fn blank_terminated_opener(line: &str) -> bool {
    // Raw text takes precedence. A closing tag such as `</script>` can
    // still start a tag-only block.
    block_tag_opener(line).is_some() || (raw_text_opener(line).is_none() && tag_only_opener(line))
}

fn block_tag_opener(line: &str) -> Option<usize> {
    static TYPE_6: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(concat!(
            r"^</?(?i-u:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup|dd|details|dialog|dir|div|dl|dt|",
            r"fieldset|figcaption|figure|footer|form|frame|frameset|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|nav|",
            r"noframes|ol|optgroup|option|p|param|section|source|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?:{}|/?>|$)"
        ), ECMASCRIPT_WHITESPACE))
        .expect("valid HTML block opener pattern")
    });
    TYPE_6.find(line).map(|m| m.end())
}

pub(super) fn raw_text_opener(line: &str) -> Option<usize> {
    static RAW_TEXT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^<(?i-u:script|pre|style|textarea)(?:{}|>|$)",
            ECMASCRIPT_WHITESPACE
        ))
        .expect("valid raw HTML opener pattern")
    });
    RAW_TEXT.find(line).map(|m| m.end())
}

fn tag_only_opener(line: &str) -> bool {
    static TYPE_7: LazyLock<Regex> = LazyLock::new(|| {
        // The tag-only opener must fill the line and cannot be self-closing.
        let space = ECMASCRIPT_WHITESPACE;
        Regex::new(&format!(
            r#"(?x)^<
                (?: /[a-zA-Z][a-zA-Z0-9_-]* {space}*
                  | [a-zA-Z][a-zA-Z0-9_-]*
                    (?: {space}+ [a-zA-Z:_][a-zA-Z0-9_.-]*
                        (?: {space}* = {space}*
                            (?: [^{space}"'=<>`]+ | '[^']*' | "[^"]*" )
                        )?
                    )* {space}*
                ) > {space}* $#"#,
        ))
        .expect("valid tag-only HTML opener pattern")
    });
    TYPE_7.is_match(line)
}
