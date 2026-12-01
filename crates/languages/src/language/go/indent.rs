use std::sync::{Arc, LazyLock};

use crate::Assoc;

use super::{
    super::{
        IndentContext, IndentOptions, StreamSettings,
        lezer::{LrIndentStrategy, indent::indent_units},
    },
    GoDocument, GoNode,
    GoNodeKind::*,
    tables, trim_js_space,
};

#[derive(Clone, Copy)]
enum Rule {
    Comment,
    If,
    Label,
    Switch,
    Block,
    Statement,
}

fn rule(term: u16, name: &str) -> Option<Rule> {
    Some(match name {
        "BlockComment" => Rule::Comment,
        "IfStatement" => Rule::If,
        "LabeledStatement" => Rule::Label,
        "SwitchBlock" | "SelectBlock" => Rule::Switch,
        "Block" => Rule::Block,
        _ if tables::STATEMENTS.contains(&term) => Rule::Statement,
        _ => return None,
    })
}

fn units(rule: Rule, after: &str) -> usize {
    let trimmed = trim_js_space(after);
    usize::from(!match rule {
        Rule::If => trimmed.starts_with('{') || starts_word(trimmed, "else"),
        Rule::Label => true,
        Rule::Switch => {
            trimmed.starts_with('}')
                || starts_word(trimmed, "case")
                || starts_word(trimmed, "default")
        }
        Rule::Statement => after.starts_with('{'),
        Rule::Comment | Rule::Block => unreachable!("these rules do not use units"),
    })
}

pub(super) fn stock_strategy(term: u16, name: &str) -> Option<&'static LrIndentStrategy> {
    static COMMENT: LazyLock<LrIndentStrategy> = LazyLock::new(|| Arc::new(|_| None));
    static IF: LazyLock<LrIndentStrategy> =
        LazyLock::new(|| indent_units(|after| units(Rule::If, after)));
    static LABEL: LazyLock<LrIndentStrategy> = LazyLock::new(|| indent_units(|_| 0));
    static SWITCH: LazyLock<LrIndentStrategy> =
        LazyLock::new(|| indent_units(|after| units(Rule::Switch, after)));
    static BLOCK: LazyLock<LrIndentStrategy> =
        LazyLock::new(|| Arc::new(|cx| cx.indent_closing('}')));
    static STATEMENT: LazyLock<LrIndentStrategy> =
        LazyLock::new(|| indent_units(|after| units(Rule::Statement, after)));
    Some(match rule(term, name)? {
        Rule::Comment => &COMMENT,
        Rule::If => &IF,
        Rule::Label => &LABEL,
        Rule::Switch => &SWITCH,
        Rule::Block => &BLOCK,
        Rule::Statement => &STATEMENT,
    })
}

pub(super) fn indentation(
    doc: &GoDocument,
    position: usize,
    settings: StreamSettings,
    options: IndentOptions<'_>,
) -> Option<usize> {
    let cx = IndentContext::new(doc.syntax_lines(), position, settings, options)?;
    let after = cx.text_after_pos(position, Assoc::After)?;
    let trimmed = trim_js_space(after);
    let inner = enter_unfinished(doc.path(position, None).last()?, position);
    for node in std::iter::successors(Some(inner), |node| node.parent()) {
        let steps = match rule(node.term(), node.kind().name()) {
            Some(Rule::Comment) => return None,
            Some(Rule::Block) => return delimited(doc, node, &cx, trimmed.starts_with('}')),
            Some(rule) => units(rule, after),
            None => {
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
                let closed = last.kind() == closer
                    && last.data().range.start == position + (after.len() - trimmed.len())
                    && !(options.simulate_double_break && cx.simulated_break() == Some(position));
                return delimited(doc, node, &cx, closed);
            }
        };
        return base_indent(doc, node, &cx)
            .map(|base| base.saturating_add(steps.saturating_mul(cx.unit())));
    }
    Some(0)
}

fn starts_word(text: &str, word: &str) -> bool {
    text.strip_prefix(word).is_some_and(|rest| {
        rest.bytes()
            .next()
            .is_none_or(|b| !b.is_ascii_alphanumeric() && b != b'_')
    })
}

fn enter_unfinished(mut node: GoNode<'_>, position: usize) -> GoNode<'_> {
    let children = &node.data().children;
    let index = children.partition_point(|&id| node.nodes[id].range.start < position);
    let mut scan = index.checked_sub(1).map(|i| GoNode {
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

fn delimited(
    doc: &GoDocument,
    node: GoNode<'_>,
    cx: &IndentContext<'_>,
    closed: bool,
) -> Option<usize> {
    if let Some((open, after)) = aligned(node, cx) {
        return Some(
            cx.column(if closed { open } else { after }, Assoc::After)?
                .max(0) as usize,
        );
    }
    let base = base_indent(doc, node, cx)?;
    Some(if closed {
        base
    } else {
        base.saturating_add(cx.unit())
    })
}

fn aligned(node: GoNode<'_>, cx: &IndentContext<'_>) -> Option<(usize, usize)> {
    let mut interior = node.children();
    // Lezer's childAfter skips a zero-width missing opener at the node start.
    let open = interior
        .find(|child| child.data().range.end > node.data().range.start)?
        .range();
    let line = cx.text().line_at(open.start)?;
    let line_end = cx
        .simulated_break()
        .filter(|&at| at > line.range.start)
        .map_or(line.range.end, |at| at.min(line.range.end));
    let next = interior.find(|next| {
        next.data().range.end > open.end && !tables::SKIPPED.contains(&next.data().term)
    })?;
    if next.data().range.start >= line_end {
        return None;
    }
    let spaces = cx
        .text()
        .slice(open.end..line.range.end)?
        .bytes()
        .take_while(|&b| b == b' ')
        .count();
    Some((open.start, open.end + spaces))
}

fn base_indent(doc: &GoDocument, node: GoNode<'_>, cx: &IndentContext<'_>) -> Option<usize> {
    let mut line = cx.text().line_at(node.data().range.start)?.range.start;
    loop {
        let mut at_break = doc.path(line, None).last()?;
        while let Some(parent) = at_break
            .parent()
            .filter(|parent| parent.data().range.start == at_break.data().range.start)
        {
            at_break = parent;
        }
        if std::iter::successors(Some(node), |node| node.parent())
            .any(|ancestor| ancestor.id == at_break.id)
        {
            return cx.line_indent(line, Assoc::After);
        }
        line = cx.text().line_at(at_break.data().range.start)?.range.start;
    }
}
