use crate::{Assoc, language::stylesheet_indent::StylesheetIndent};

use super::{
    super::{IndentContext, IndentOptions, StreamSettings},
    CssDocument, CssNode,
    CssNodeKind::*,
    trim_js_space,
};

pub(super) fn indentation(
    doc: &CssDocument,
    position: usize,
    settings: StreamSettings,
    options: IndentOptions<'_>,
) -> Option<usize> {
    let lines = if doc.uses_lone_cr_breaks() == Some(true) {
        doc.syntax_lines()
    } else {
        doc.text()
    };
    let cx = IndentContext::new(lines, position, settings, options)?;
    with_context(doc, StylesheetIndent::standalone(&cx), Some(0))
}

pub(super) fn with_context(
    doc: &CssDocument,
    scope: StylesheetIndent<'_>,
    fallback: Option<usize>,
) -> Option<usize> {
    let cx = scope.context;
    let position = scope.position()?;
    let inner = enter_unfinished(doc.path(position, false).last()?, position);
    let at = cx.position();
    for node in std::iter::successors(Some(inner), |node| node.parent()) {
        if node.kind() == Declaration {
            return Some(base_indent(doc, node, scope)?.saturating_add(cx.unit()));
        }
        let Some(open) = node.children().next() else {
            continue;
        };
        let closer = match open.kind() {
            OpenBrace => CloseBrace,
            OpenBracket => CloseBracket,
            OpenParen => CloseParen,
            _ => continue,
        };
        let last = node.children().next_back()?;
        let after = cx.text_after_pos(at, Assoc::After)?;
        let leading = after.len() - trim_js_space(after).len();
        let closed = last.kind() == closer
            && scope.source(last.data().range.start) == at + leading
            && !(cx.options().simulate_double_break && cx.simulated_break() == Some(at));
        if let Some(aligned) = alignment(node, open, scope) {
            let at = if closed {
                scope.source(open.data().range.start)
            } else {
                aligned
            };
            return Some(cx.column(at, Assoc::After)?.max(0) as usize);
        }
        let base = base_indent(doc, node, scope)?;
        return Some(if closed {
            base
        } else {
            base.saturating_add(cx.unit())
        });
    }
    fallback
}

fn enter_unfinished(mut node: CssNode<'_>, position: usize) -> CssNode<'_> {
    let children = &node.data().children;
    let i = children.partition_point(|&id| node.nodes[id].range.start < position);
    let mut scan = i.checked_sub(1).map(|i| CssNode {
        id: children[i],
        ..node
    });
    while let Some(candidate) = scan {
        let mut children = candidate.children();
        let Some(last) = children
            .next_back()
            .filter(|last| last.data().range.end == candidate.data().range.end)
        else {
            break;
        };
        if last.kind() == Error && last.data().range.is_empty() {
            node = candidate;
            scan = children.next_back();
        } else {
            scan = Some(last);
        }
    }
    node
}

fn alignment(node: CssNode<'_>, open: CssNode<'_>, scope: StylesheetIndent<'_>) -> Option<usize> {
    let cx = scope.context;
    // Recovery can omit the missing attribute name entirely. Its lone closer
    // is not an alignment anchor for that incomplete selector.
    if node.kind() == AttributeSelector && node.children().len() == 2 {
        return None;
    }
    let range = &open.data().range;
    let end_of_open = scope.source(range.end);
    let line = cx.text().line_at(scope.source(range.start))?;
    let line_end = cx
        .simulated_break()
        .filter(|&at| at > line.range.start)
        .map_or(line.range.end, |at| at.min(line.range.end));
    let next = node.children().skip(1).find(|next| {
        next.data().range.end > range.end && !matches!(next.kind(), Comment | Error)
    })?;
    if scope.source(next.data().range.start) >= line_end {
        return None;
    }
    let spaces = cx
        .text()
        .slice(end_of_open..line.range.end)?
        .bytes()
        .take_while(|&byte| byte == b' ')
        .count();
    Some(end_of_open + spaces)
}

fn base_indent(doc: &CssDocument, node: CssNode<'_>, scope: StylesheetIndent<'_>) -> Option<usize> {
    let cx = scope.context;
    let start = scope.source(node.data().range.start);
    let mut line = cx.text().line_at(start)?.range.start;
    loop {
        let local = scope.syntax_at_line_start(line)?;
        let mut at_break = doc.path(local, false).last()?;
        while let Some(parent) = at_break
            .parent()
            .filter(|parent| parent.data().range.start == at_break.data().range.start)
        {
            at_break = parent;
        }
        if scope.source(at_break.data().range.end) > start
            || scope.source(at_break.data().range.start) >= line
        {
            return cx.line_indent(line, Assoc::After);
        }
        let prior = cx
            .text()
            .line_at(scope.source(at_break.data().range.start))?
            .range
            .start;
        if prior >= line {
            return cx.line_indent(line, Assoc::After);
        }
        line = prior;
    }
}
