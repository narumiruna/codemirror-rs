use std::{borrow::Cow, ops::Range};

use super::{Context, Node, ReferenceBreak, inline, line_end, line_start, prefix, skip_indent};
use crate::language::markdown::MarkdownNodeKind::*;

/// A definition can start a leaf. It cannot interrupt prose, code, or HTML.
pub(super) fn recover(
    source: &str,
    parent: &mut Node,
    contexts: &[Context],
    breaks: &mut Vec<ReferenceBreak>,
) {
    let candidate = |n: &Node| {
        matches!(n.kind, Paragraph | SetextHeading1 | SetextHeading2)
            && source.as_bytes().get(n.range.start) == Some(&b'[')
    };
    if parent.children.iter().any(candidate) {
        for leaf in std::mem::take(&mut parent.children) {
            if candidate(&leaf) {
                split_leaf(source, contexts, leaf, &mut parent.children, breaks);
            } else {
                parent.children.push(leaf);
            }
        }
    }
}

fn split_leaf(
    source: &str,
    contexts: &[Context],
    mut leaf: Node,
    nodes: &mut Vec<Node>,
    breaks: &mut Vec<ReferenceBreak>,
) {
    let start = leaf.range.start;
    let end = if leaf.kind == Paragraph {
        leaf.range.end
    } else {
        // The underline is not part of a pending label, URL, or title.
        line_start(source, leaf.children[0].range.start) - 1
    };
    if source[start..end].contains("]:") {
        let input = leaf_text(source, start..end, contexts);
        let mut at = 0;
        while input.as_bytes().get(at) == Some(&b'[') {
            let Some(mut definition) = inline::definition(&input, at..input.len()) else {
                break;
            };
            let eol = line_end(&input, definition.range.end);
            if skip_indent(&input, definition.range.end) != eol {
                break;
            }
            definition.range.end = eol;
            definition.shift(start as isize);
            nodes.push(definition);
            if start + eol == leaf.range.end {
                return;
            }

            // Restart the block parser on the following line. It can be a
            // new heading body, a thematic break, or outside this container.
            let line = start + eol + 1;
            let base = prefix(source, line, contexts);
            breaks.push(ReferenceBreak {
                line,
                prefix_end: base.unmatched.unwrap_or(base.pos),
            });
            leaf.range.start = skip_indent(source, base.pos).min(leaf.range.end);
            at = leaf.range.start - start;
        }
        if leaf.range.start >= end {
            // Only the former underline remains, pending the block reparse.
            leaf.kind = Paragraph;
            leaf.children.clear();
        }
    }
    if !leaf.range.is_empty() {
        nodes.push(leaf);
    }
}

/// Scrub only consumed container prefixes. Literal `>` in a URL and the
/// positions of all inline nodes must survive, including on lazy lines.
fn leaf_text<'a>(source: &'a str, range: Range<usize>, contexts: &[Context]) -> Cow<'a, str> {
    let raw = &source[range.clone()];
    if contexts.is_empty() || !raw.contains('\n') {
        return Cow::Borrowed(raw);
    }
    let mut text = raw.as_bytes().to_vec();
    let mut line = line_end(source, range.start) + 1;
    while line < range.end {
        let pos = prefix(source, line, contexts).pos.min(range.end);
        text[line - range.start..pos - range.start].fill(b' ');
        line = line_end(source, line) + 1;
    }
    Cow::Owned(String::from_utf8(text).expect("prefixes are ASCII"))
}
