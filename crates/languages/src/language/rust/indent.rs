use std::sync::{Arc, LazyLock};

use crate::Assoc;

use super::{
    super::{
        IndentContext, IndentOptions, StreamSettings,
        lezer::{CLOSED_BY, INDENT, LrIndentStrategy, LrUnitIndent, service_node::Coordinates},
        utf16::is_indent_whitespace,
    },
    RustDocument, RustNode,
    RustNodeKind::*,
    stock_node_types, trim_js_space,
};

pub(super) fn stock_strategy(term: u16) -> Option<&'static LrIndentStrategy> {
    static RULES: LazyLock<[LrIndentStrategy; 4]> = LazyLock::new(|| {
        [
            Arc::new(|cx| {
                let lines = cx.line_context();
                let after = lines.text_after_pos(lines.position(), Assoc::After)?;
                Some(
                    cx.base_indent()?
                        .saturating_add(if_extra(trim_js_space(after), lines.unit())),
                )
            }),
            Arc::new(|_| None),
            Arc::new(|cx| cx.continue_indent()),
            Arc::new(|cx| Some(cx.base_indent()?.saturating_add(cx.line_context().unit()))),
        ]
    });
    Some(&RULES[stock_rule_index(term)?])
}

pub(super) fn stock_unit_strategy(term: u16) -> Option<LrUnitIndent> {
    static RULES: LazyLock<[LrUnitIndent; 4]> = LazyLock::new(|| {
        [
            Arc::new(|cx| {
                let context = cx.context();
                let after = context.text_after_pos(cx.position(), Assoc::After)?;
                let space = after
                    .iter()
                    .take_while(|&&unit| is_indent_whitespace(unit))
                    .count();
                let trimmed = &after[space..];
                let else_keyword =
                    trimmed
                        .strip_prefix(&[0x65, 0x6c, 0x73, 0x65])
                        .is_some_and(|rest| {
                            !matches!(
                                rest.first(),
                                Some(0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a)
                            )
                        });
                let continued = !else_keyword && !trimmed.starts_with(&[0x7b]);
                Some(
                    cx.base_indent()?
                        .saturating_add(if continued { context.unit() } else { 0 }),
                )
            }),
            Arc::new(|_| None),
            Arc::new(|cx| cx.continue_indentation()),
            Arc::new(|cx| Some(cx.base_indent()?.saturating_add(cx.context().unit()))),
        ]
    });
    Some(RULES[stock_rule_index(term)?].clone())
}

fn stock_rule_index(term: u16) -> Option<usize> {
    // Exact rows from @codemirror/lang-rust 6.0.2. AttributeItem has
    // its own rule, even where it also belongs to the Statement group.
    Some(match term {
        64 => 0,
        7 | 35 => 1,
        182 | 206 => 2,
        45 | 115 | 165 | 172 | 173 | 175 | 178 | 179 | 183 | 207 | 212 | 214 | 218 | 220 | 222
        | 223 | 225 | 226 | 227 | 235 | 236 | 237 => 3,
        _ => return None,
    })
}

pub(super) fn has_configured_indentation(doc: &RustDocument) -> bool {
    let rows = doc.node_types();
    let stock = stock_node_types();
    !rows.same_set(stock)
        && rows.iter().zip(stock.iter()).any(|(row, stock)| {
            row.prop(&CLOSED_BY) != stock.prop(&CLOSED_BY)
                || match (
                    row.prop(&INDENT).and_then(Option::as_ref),
                    stock.prop(&INDENT).and_then(Option::as_ref),
                ) {
                    (Some(rule), Some(stock)) => !Arc::ptr_eq(rule, stock),
                    (None, None) => false,
                    _ => true,
                }
        })
}

pub(super) fn indentation(
    doc: &RustDocument,
    position: usize,
    settings: StreamSettings,
    options: IndentOptions<'_>,
) -> Option<usize> {
    let cx = IndentContext::new(doc.syntax_lines(), position, settings, options)?;
    indentation_from(
        doc,
        Some(indentation_node(doc, position)?),
        &cx,
        Coordinates::Linear(0),
        None,
    )
}

pub(in crate::language) fn indentation_node(
    doc: &RustDocument,
    position: usize,
) -> Option<RustNode<'_>> {
    Some(enter_unfinished(doc.path(position, None).last()?, position))
}

type RunCustom<'tree, 'run> = dyn Fn(RustNode<'tree>, &LrIndentStrategy) -> Option<usize> + 'run;

pub(in crate::language) fn indentation_from<'a>(
    doc: &'a RustDocument,
    start: Option<RustNode<'a>>,
    cx: &IndentContext<'_>,
    coordinates: Coordinates<'_>,
    run_custom: Option<&RunCustom<'a, '_>>,
) -> Option<usize> {
    let source = |at| coordinates.source(at);
    let base = |node| match coordinates {
        Coordinates::Linear(0) => base_indent(doc, node, cx),
        _ => callback_base_indent(doc, node, cx, coordinates),
    };
    let position = cx.position();
    let after = cx.text_after_pos(position, Assoc::After)?;
    let trimmed = trim_js_space(after);
    for node in std::iter::successors(start, |node| node.parent()) {
        let mut use_stock = true;
        if let Some(run) = run_custom
            && let Some(row) = node.node_type()
            && let Some(rule) = row.prop(&INDENT)
        {
            // Keep the specialized Rust behavior when the stock rule is unchanged.
            match rule {
                Some(rule)
                    if stock_strategy(row.term()).is_some_and(|stock| Arc::ptr_eq(stock, rule)) => {
                }
                Some(rule) => return run(node, rule),
                None => use_stock = false,
            }
        }
        if use_stock {
            match node.kind() {
                String | BlockComment => return None,
                AttributeItem => continue,
                IfExpression => {
                    return Some(base(node)?.saturating_add(if_extra(trimmed, cx.unit())));
                }
                _ if node.kind() == MatchArm || node.data().statement => {
                    return Some(base(node)?.saturating_add(cx.unit()));
                }
                _ => {}
            }
        }
        let Some(open) = node.children().next() else {
            continue;
        };
        let last = node.children().next_back()?;
        let closes = if let Some(row) = open.node_type().filter(|_| run_custom.is_some()) {
            let Some(closers) = row.prop(&CLOSED_BY) else {
                continue;
            };
            // An empty list still selects delimiter indentation, but never a closer.
            let name = last
                .node_type()
                .map_or_else(|| last.kind().name(), |row| row.name());
            closers.iter().any(|closer| closer == name)
        } else {
            let closer = match open.kind() {
                OpenBrace => CloseBrace,
                OpenBracket => CloseBracket,
                OpenParen => CloseParen,
                _ => continue,
            };
            last.kind() == closer
        };
        let closed = closes
            && source(last.data().range.start) == position + (after.len() - trimmed.len())
            && !cx.at_double_break();
        if let Some((open, after)) = aligned(node, cx, source) {
            let at = if closed { open } else { after };
            return Some(cx.column(at, Assoc::After)?.max(0) as usize);
        }
        let base = base(node)?;
        return Some(if closed {
            base
        } else {
            base.saturating_add(cx.unit())
        });
    }
    matches!(coordinates, Coordinates::Linear(_)).then_some(0)
}

fn if_extra(trimmed: &str, unit: usize) -> usize {
    let else_keyword = trimmed.strip_prefix("else").is_some_and(|rest| {
        rest.bytes()
            .next()
            .is_none_or(|b| !b.is_ascii_alphanumeric() && b != b'_')
    });
    if trimmed.starts_with('{') || else_keyword {
        0
    } else {
        unit
    }
}

fn enter_unfinished(mut node: RustNode<'_>, position: usize) -> RustNode<'_> {
    let children = &node.data().children;
    let index = children.partition_point(|&id| node.nodes[id].range.start < position);
    let mut scan = index.checked_sub(1).map(|i| RustNode {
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

fn aligned(
    node: RustNode<'_>,
    cx: &IndentContext<'_>,
    source: impl Fn(usize) -> usize,
) -> Option<(usize, usize)> {
    // firstChild selects the delimiter rule, but childAfter(node.from)
    // supplies its alignment anchor. Skip a zero-width missing opener.
    let mut children = node.children();
    let open = children.find(|n| n.data().range.end > node.data().range.start)?;
    let range = &open.data().range;
    let end = source(range.end);
    let line = cx.text().line_at(source(range.start))?;
    let line_end = cx
        .simulated_break()
        .filter(|&at| at > line.range.start)
        .map_or(line.range.end, |at| at.min(line.range.end));
    let next = children.find(|next| {
        let range_end = next.data().range.end;
        range_end > range.end
            && !matches!(next.kind(), LineComment | BlockComment | Shebang | Error)
    });
    if next.is_some_and(|next| source(next.data().range.start) < line_end) {
        let spaces = cx
            .text()
            .slice(end..line.range.end)?
            .bytes()
            .take_while(|&b| b == b' ')
            .count();
        Some((source(range.start), end + spaces))
    } else {
        None
    }
}

fn base_indent(doc: &RustDocument, node: RustNode<'_>, cx: &IndentContext<'_>) -> Option<usize> {
    let start = node.data().range.start;
    let lines = cx.text();
    let mut line = lines.line_at(start)?.range.start;
    loop {
        let at_break = covering_node(doc, line)?;
        if at_break.data().range.end > start || at_break.data().range.start >= line {
            return cx.line_indent(line, Assoc::After);
        }
        line = lines.line_at(at_break.data().range.start)?.range.start;
    }
}

pub(in crate::language) fn callback_base_indent(
    doc: &RustDocument,
    node: RustNode<'_>,
    cx: &IndentContext<'_>,
    coordinates: Coordinates<'_>,
) -> Option<usize> {
    let source = |at| coordinates.source(at);
    let text = cx.text();
    let mut line = text.line_at(source(node.data().range.start))?.range.start;
    loop {
        let local = coordinates.local(line, Assoc::After);
        // A host prefix can put the physical line start outside Rust.
        let Some(at_break) = local.and_then(|at| covering_node(doc, at)) else {
            return cx.line_indent(line, Assoc::After);
        };
        let earlier = text
            .line_at(source(at_break.data().range.start))?
            .range
            .start;
        if earlier >= line
            || std::iter::successors(Some(node), |node| node.parent())
                .any(|node| node.id == at_break.id)
        {
            return cx.line_indent(line, Assoc::After);
        }
        line = earlier;
    }
}

fn covering_node(doc: &RustDocument, line: usize) -> Option<RustNode<'_>> {
    let mut at_break = doc.path(line, None).last()?;
    while let Some(parent) = at_break
        .parent()
        .filter(|parent| parent.data().range.start == at_break.data().range.start)
    {
        at_break = parent;
    }
    Some(at_break)
}
