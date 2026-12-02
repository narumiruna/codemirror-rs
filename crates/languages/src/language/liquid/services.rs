use std::{cmp::Reverse, ops::Range};

use crate::Assoc;

use super::{
    super::IndentContext,
    IndentOptions, LiquidDocument, LiquidNode,
    LiquidNodeKind::{self, *},
    StreamSettings, trim_space,
};

pub(super) fn fold_range(node: LiquidNode<'_>) -> Option<Range<usize>> {
    if !matches!(
        node.kind(),
        IfDirective
            | UnlessDirective
            | CaseDirective
            | ForDirective
            | CaptureDirective
            | RawDirective
            | Comment
    ) {
        return None;
    }
    let first = node.children().next().filter(|child| child.kind() == Tag)?;
    let last = node.children().next_back()?;
    let start = first.range().end;
    let end = if last.kind() == EndTag {
        last.range().start
    } else {
        node.range().end
    };
    (start < end).then_some(start..end)
}

pub(super) fn foldable(
    doc: &LiquidDocument,
    line_start: usize,
    line_end: usize,
) -> Option<Range<usize>> {
    doc.text().slice(line_start..line_end)?;
    let liquid = doc
        .path(line_end, true)
        .filter_map(fold_range)
        .find(|range| line_start <= range.start && range.start <= line_end && line_end < range.end);
    let html = doc
        .html()
        .and_then(|html| html.foldable(line_start, line_end));
    liquid
        .into_iter()
        .chain(html)
        .min_by_key(|range| (range.start, Reverse(range.end)))
}

pub(super) fn indentation(
    doc: &LiquidDocument,
    position: usize,
    settings: StreamSettings,
    options: IndentOptions<'_>,
) -> Option<usize> {
    let cx = IndentContext::new(doc.text(), position, settings, options)?;
    let lookahead = cx.text_after_pos(position, Assoc::After)?;
    let after = trim_space(lookahead);
    let command = trim_space(
        after
            .strip_prefix("{%-")
            .or_else(|| after.strip_prefix("{%"))
            .unwrap_or(after),
    );
    let deepest = enter_unfinished(doc.path(position, false).last()?, position);
    let mut directive = None;
    for node in std::iter::successors(Some(deepest), |node| node.parent()) {
        match node.kind() {
            Tag => return delimited(doc, node, &cx, after.starts_with("%}")),
            IfDirective | UnlessDirective | CaseDirective | ForDirective | CaptureDirective => {
                let base = cx.line_indent(node.range().start, Assoc::After)?;
                if directive_closing(node.kind(), command) {
                    return Some(base);
                }
                directive = Some(base.saturating_add(cx.unit()));
                break;
            }
            // The pinned grammar calls tablerow's node TableDirective, which
            // does not match the package's TablerowDirective indent rule.
            _ => {
                if let Some(closer) = node.children().next().and_then(closed_by) {
                    let closing = !cx.at_double_break()
                        && node.children().next_back().is_some_and(|last| {
                            last.kind() == closer
                                && last.range().start == position + (lookahead.len() - after.len())
                        });
                    return delimited(doc, node, &cx, closing);
                }
            }
        }
    }
    if let Some(html) = doc.html()
        && let Some(indent) = html.indentation(doc.text(), position, settings, options)
        && indent.is_none_or(|indent| directive.is_none() || indent > 0 || after.starts_with("</"))
    {
        return indent;
    }
    directive.or(Some(0))
}

fn directive_closing(kind: LiquidNodeKind, after: &str) -> bool {
    fn word(ch: char) -> bool {
        ch.is_ascii_alphanumeric() || ch == '_'
    }
    let matches = |start| {
        after
            .strip_prefix(start)
            .is_some_and(|rest| !rest.starts_with(word))
    };
    match kind {
        IfDirective => ["endif", "else", "elsif"].into_iter().any(matches),
        CaseDirective => ["endcase", "when"].into_iter().any(matches),
        _ => after
            .strip_prefix("end")
            .is_some_and(|rest| rest.starts_with(word)),
    }
}

fn closed_by(open: LiquidNode<'_>) -> Option<LiquidNodeKind> {
    Some(match open.kind() {
        TagStart => TagEnd,
        InterpolationStart => InterpolationEnd,
        OpenParen => CloseParen,
        _ => return None,
    })
}

fn delimited(
    doc: &LiquidDocument,
    node: LiquidNode<'_>,
    cx: &IndentContext<'_>,
    closing: bool,
) -> Option<usize> {
    if let Some((start, end)) = alignment(node, cx) {
        return cx
            .column(if closing { start } else { end }, Assoc::After)
            .map(|column| column.max(0) as usize);
    }
    let base = base_indent(doc, node, cx)?;
    Some(base.saturating_add(if closing { 0 } else { cx.unit() }))
}

fn alignment(node: LiquidNode<'_>, cx: &IndentContext<'_>) -> Option<(usize, usize)> {
    let open = node.children().next()?.range();
    let line = cx.text().line_at(open.start)?;
    let line_end = cx
        .options()
        .simulate_break
        .filter(|&point| point > line.range.start)
        .map_or(line.range.end, |point| point.min(line.range.end));
    // Skipped comments and errors cannot align a continuation. The real final
    // child can, including a closing token after an inline comment.
    let next = node.children().skip(1).find(|child| {
        child.range().end > open.end && !matches!(child.kind(), InlineComment | Error)
    })?;
    if next.range().start >= line_end {
        return None;
    }
    let spaces = cx
        .text()
        .slice(open.end..line.range.end)?
        .bytes()
        .take_while(|&byte| byte == b' ')
        .count();
    Some((open.start, open.end + spaces))
}

fn base_indent(
    doc: &LiquidDocument,
    node: LiquidNode<'_>,
    cx: &IndentContext<'_>,
) -> Option<usize> {
    let start = node.range().start;
    let mut reference = cx.text().line_at(start)?.range.start;
    // If an earlier sibling (or cousin) covers the start of the line, follow
    // it back to its opening line. Resolve only in the Liquid tree.
    loop {
        let mut at_break = doc.path(reference, false).last()?;
        while let Some(parent) = at_break
            .parent()
            .filter(|parent| parent.range().start == at_break.range().start)
        {
            at_break = parent;
        }
        let range = at_break.range();
        if range.end > start || range.start >= reference {
            return cx.line_indent(reference, Assoc::After);
        }
        reference = cx.text().line_at(range.start)?.range.start;
    }
}

fn enter_unfinished(mut node: LiquidNode<'_>, position: usize) -> LiquidNode<'_> {
    let children = &node.data().children;
    let index = children.partition_point(|&id| node.nodes[id].range.start < position);
    let mut scan = index.checked_sub(1).map(|i| LiquidNode {
        id: children[i],
        ..node
    });
    while let Some(candidate) = scan {
        let mut children = candidate.children();
        let Some(last) = children
            .next_back()
            .filter(|child| child.range().end == candidate.range().end)
        else {
            break;
        };
        if last.kind() == Error && last.range().is_empty() {
            node = candidate;
            scan = children.next_back();
        } else {
            scan = Some(last);
        }
    }
    node
}
