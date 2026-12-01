use crate::{Assoc, language::stylesheet_indent::StylesheetIndent};

use super::super::{IndentContext, IndentOptions, StreamSettings};
use super::{SassDialect, SassDocument, SassNode};

pub(super) fn indentation(
    doc: &SassDocument,
    position: usize,
    settings: StreamSettings,
    options: IndentOptions<'_>,
) -> Option<usize> {
    let lines = doc.editor_lines.as_ref().unwrap_or(doc.text());
    let cx = IndentContext::new(lines, position, settings, options)?;
    with_context(doc, StylesheetIndent::standalone(&cx), Some(0))
}

pub(super) fn with_context(
    doc: &SassDocument,
    scope: StylesheetIndent<'_>,
    fallback: Option<usize>,
) -> Option<usize> {
    let cx = scope.context;
    let position = scope.position()?;
    let inner = enter_unfinished(doc.path(position, 0).last()?, position);
    let at = cx.position();
    for node in std::iter::successors(Some(inner), |node| node.parent()) {
        if node.name() == "Declaration"
            || doc.dialect() == SassDialect::Indented && matches!(node.name(), "Block" | "RuleSet")
        {
            return Some(base_indent(doc, node, scope)?.saturating_add(cx.unit()));
        }
        let Some(open) = node.children().next() else {
            continue;
        };
        let closer = match open.name() {
            "{" => "}",
            "[" => "]",
            "(" => ")",
            "InterpolationStart" => "InterpolationEnd",
            "InterpolationEnd" => "InterpolationStart",
            _ => continue,
        };
        let last = node.children().next_back()?;
        let after = cx.text_after_pos(at, Assoc::After)?;
        let rest = after.trim_start_matches(|ch: char| {
            ch.is_whitespace() && ch != '\u{85}' || ch == '\u{feff}'
        });
        let closed = last.name() == closer
            && scope.source(last.range().start) == at + (after.len() - rest.len())
            && !(cx.options().simulate_double_break && cx.simulated_break() == Some(at));
        if let Some(aligned) = alignment(node, open, scope) {
            let at = if closed {
                scope.source(open.range().start)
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

fn enter_unfinished(mut node: SassNode<'_>, pos: usize) -> SassNode<'_> {
    let mut scan = node.children().rfind(|child| child.range().start < pos);
    while let Some(candidate) = scan {
        let mut children = candidate.children();
        let Some(last) = children
            .next_back()
            .filter(|last| last.range().end == candidate.range().end)
        else {
            break;
        };
        if last.is_error() && last.range().is_empty() {
            node = candidate;
            scan = children.next_back();
        } else {
            scan = Some(last);
        }
    }
    node
}

fn alignment(node: SassNode<'_>, open: SassNode<'_>, scope: StylesheetIndent<'_>) -> Option<usize> {
    let cx = scope.context;
    let range = open.range();
    let end_of_open = scope.source(range.end);
    let line = cx.text().line_at(scope.source(range.start))?;
    let line_end = cx
        .simulated_break()
        .filter(|&at| at > line.range.start)
        .map_or(line.range.end, |at| at.min(line.range.end));
    let mut children = node.children();
    children.next();
    children.next_back();
    let next = children.find(|child| {
        child.range().end > range.end && !matches!(child.name(), "Comment" | "LineComment")
    })?;
    if scope.source(next.range().start) >= line_end {
        return None;
    }
    let gap = cx.text().slice(end_of_open..line.range.end)?;
    Some(end_of_open + gap.bytes().take_while(|&byte| byte == b' ').count())
}

fn base_indent(
    doc: &SassDocument,
    node: SassNode<'_>,
    scope: StylesheetIndent<'_>,
) -> Option<usize> {
    let cx = scope.context;
    let mut line = cx
        .text()
        .line_at(scope.source(node.range().start))?
        .range
        .start;
    loop {
        let local = scope.syntax_at_line_start(line)?;
        let mut at_break = doc.path(local, 0).last()?;
        while let Some(parent) = at_break
            .parent()
            .filter(|parent| parent.range().start == at_break.range().start)
        {
            at_break = parent;
        }
        if std::iter::successors(Some(node), |ancestor| ancestor.parent())
            .any(|ancestor| ancestor.id == at_break.id)
        {
            return cx.line_indent(line, Assoc::After);
        }
        let prior = cx
            .text()
            .line_at(scope.source(at_break.range().start))?
            .range
            .start;
        if prior >= line {
            return cx.line_indent(line, Assoc::After);
        }
        line = prior;
    }
}
