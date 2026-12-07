use std::ops::Range;

use super::super::MarkdownNodeKind::*;
use super::{
    BlockEdit, Context, Node, column, item_context, line_end, line_start, prefix, skip_indent,
};

pub(super) struct Interruption {
    marker: Range<usize>,
    blank_prefix: Option<Range<usize>>,
}

impl Interruption {
    pub(super) fn edit(&self) -> (usize, BlockEdit) {
        match &self.blank_prefix {
            Some(prefix) => (prefix.start, BlockEdit::BlankLine(prefix.end)),
            None => (
                self.marker.start,
                BlockEdit::OrderedStart(self.marker.len() - 1),
            ),
        }
    }
}

/// Outside an ordered list, only `1.` or `1)` with content interrupts an
/// open paragraph. Pulldown can close a quote or bullet item and start a new
/// ordered list instead. Hide only the punctuation of verified adjacent items
/// from the block tokenizer. Inline parsing still sees the original text.
pub(super) fn lazy_markers(
    source: &str,
    parent: &Node,
    contexts: &[Context],
    edits: &mut Vec<(usize, BlockEdit)>,
) {
    if !parent.children.iter().any(|n| n.kind == OrderedList)
        || contexts.iter().any(|c| matches!(c, Context::Item { marker, .. } if source.as_bytes()[*marker].is_ascii_digit())) { return; }
    let mut previous = None;
    for child in &parent.children {
        if child.kind != OrderedList {
            let mut leaf = child;
            while matches!(leaf.kind, Blockquote | ListItem | BulletList) {
                let Some(last) = leaf.children.last() else {
                    break;
                };
                leaf = last;
            }
            previous = (leaf.kind == Paragraph).then_some(leaf.range.end);
            continue;
        }
        for item in &child.children {
            let Some(mark) = item.children.first().filter(|n| n.kind == ListMark) else {
                previous = None;
                break;
            };
            if previous.and_then(|end| end.checked_add(1))
                != Some(line_start(source, mark.range.start))
            {
                previous = None;
                break;
            }
            let digits = &source[mark.range.start..mark.range.end - 1];
            if digits == "1"
                && skip_indent(source, mark.range.end) < line_end(source, mark.range.end)
            {
                previous = None;
                break;
            }
            edits.push((
                mark.range.end - 1,
                BlockEdit::Replace { len: 1, byte: b'x' },
            ));
            // Do not project markers after a blank gap, code, or a container
            // newly opened by the contents of this item.
            previous = match &item.children[1..] {
                [] => Some(line_end(source, mark.range.end)),
                [paragraph]
                    if paragraph.kind == Paragraph
                        && line_start(source, paragraph.range.start)
                            == line_start(source, mark.range.start) =>
                {
                    Some(paragraph.range.end)
                }
                _ => None,
            };
        }
    }
}

pub(super) fn interruptions(source: &str, root: &Node) -> Vec<Interruption> {
    let mut edits = Vec::new();
    collect(source, root, &mut Vec::new(), false, &mut edits);
    edits
}

fn collect(
    source: &str,
    node: &Node,
    contexts: &mut Vec<Context>,
    in_ordered: bool,
    edits: &mut Vec<Interruption>,
) {
    let context = match node.kind {
        Blockquote => Some(Context::Quote(node.range.start)),
        ListItem => {
            let Some(mark) = node.children.first().filter(|mark| mark.kind == ListMark) else {
                return;
            };
            let line = line_start(source, mark.range.start);
            Some(item_context(
                source,
                &mark.range,
                line,
                prefix(source, line, contexts).indent,
            ))
        }
        Document | BulletList | OrderedList => None,
        Paragraph | SetextHeading1 | SetextHeading2 if in_ordered => {
            edits.extend(first_interruption(source, &node.range, contexts));
            return;
        }
        _ => return,
    };
    if let Some(context) = context {
        contexts.push(context);
    }
    for child in &node.children {
        collect(
            source,
            child,
            contexts,
            in_ordered || node.kind == OrderedList,
            edits,
        );
    }
    if context.is_some() {
        contexts.pop();
    }
}

fn first_interruption(
    source: &str,
    range: &Range<usize>,
    contexts: &[Context],
) -> Option<Interruption> {
    // Lezer's interrupt rule checks for any open ordered list. Require a
    // complete prefix here: Pulldown already allows non-1 markers when it
    // leaves the current container, and this pass does not repair prefixes.
    // Stop at the first interrupt in each original leaf. Any later line
    // could belong to code, HTML, or a definition after this split.
    let mut line = line_end(source, range.start) + 1;
    while line < range.end {
        let end = line_end(source, line);
        let base = prefix(source, line, contexts);
        let start = skip_indent(source, base.pos);
        let text = &source[start..end];
        if base.complete && column(source, line, start) - base.indent < 4 {
            let digits = text.bytes().take_while(u8::is_ascii_digit).count();
            if (1..=9).contains(&digits)
                && matches!(text.as_bytes().get(digits), Some(b'.' | b')'))
                && text
                    .as_bytes()
                    .get(digits + 1)
                    .is_none_or(|b| matches!(b, b' ' | b'\t'))
            {
                let marker = start..start + digits + 1;
                let blank = skip_indent(source, marker.end) == end;
                // A blank item needs a paragraph break even if its start
                // is 1. Copy the container prefix onto a virtual blank
                // line; never add fake paragraph content to the item.
                if blank {
                    // Do not copy tabs across a projected quote prefix.
                    return (!source[line..base.pos].contains('\t')).then_some(Interruption {
                        marker,
                        blank_prefix: Some(line..base.pos),
                    });
                }
                if text[..digits].trim_start_matches('0') != "1" {
                    return Some(Interruption {
                        marker,
                        blank_prefix: None,
                    });
                }
            }
        }
        line = end + 1;
    }
    None
}

pub(super) fn recognized(root: &Node, mut edits: &[Interruption]) -> bool {
    fn visit(node: &Node, edits: &mut &[Interruption], ordered: usize) {
        let Some(edit) = edits
            .first()
            .filter(|edit| node.range.contains(&edit.marker.start))
        else {
            return;
        };
        if node.kind == ListMark && ordered >= 2 && node.range == edit.marker {
            *edits = &edits[1..];
        } else {
            for child in &node.children {
                visit(
                    child,
                    edits,
                    ordered + usize::from(node.kind == OrderedList),
                );
            }
        }
    }
    // Do not use a projection if its rewritten marker is still prose or
    // moved outside its ordered-list ancestry after the structural changes.
    visit(root, &mut edits, 0);
    edits.is_empty()
}
