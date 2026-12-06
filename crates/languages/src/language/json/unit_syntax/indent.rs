use std::sync::{Arc, LazyLock};

use crate::{
    Assoc,
    language::{
        lezer::{CLOSED_BY, LrUnitIndent, LrUnitIndentContext, NodeProp},
        utf16::{IndentContext, is_indent_whitespace},
    },
};

use super::JsonUnitNode;

/// An indentation strategy on a lossless JSON node.
pub type JsonUnitIndent =
    Arc<dyn Fn(&JsonUnitIndentContext<'_, '_>) -> Option<usize> + Send + Sync>;

/// The strategy on this node type. An explicit `None` removes it and lets
/// the delimiter rule or an ancestor supply indentation.
pub static UNIT_INDENT: LazyLock<NodeProp<Option<JsonUnitIndent>>> = LazyLock::new(NodeProp::new);

/// The selected node and the active indentation query, in UTF-16 units.
pub struct JsonUnitIndentContext<'a, 'state> {
    node: JsonUnitNode<'a>,
    context: &'a IndentContext<'state>,
    position: usize,
}

impl<'a, 'state> JsonUnitIndentContext<'a, 'state> {
    pub fn node(&self) -> JsonUnitNode<'a> {
        self.node
    }

    pub fn context(&self) -> &'a IndentContext<'state> {
        self.context
    }

    pub fn position(&self) -> usize {
        self.position
    }

    pub fn base_indent(&self) -> Option<usize> {
        self.node
            .syntax
            .base_indent(self.context, self.node.range().start)
    }

    /// Ask the next ancestor for indentation with the same query options.
    pub fn continue_indentation(&self) -> Option<usize> {
        indent_from(self.node.parent(), self.context, self.position)
    }

    fn first_non_space(&self) -> Option<(usize, Option<u16>)> {
        let after = self.context.text_after_pos(self.position, Assoc::After)?;
        let spaces = after
            .iter()
            .take_while(|&&unit| is_indent_whitespace(unit))
            .count();
        Some((self.position + spaces, after.get(spaces).copied()))
    }
}

pub(super) fn continued_indent(closer: u16) -> JsonUnitIndent {
    Arc::new(move |cx| continued_column(cx.context(), cx.position(), closer, || cx.base_indent()))
}

pub(in crate::language::json) fn stock_lr_indent_rules() -> [LrUnitIndent; 2] {
    [0x7d, 0x5d].map(|closer| {
        let rule: LrUnitIndent = Arc::new(move |cx: &LrUnitIndentContext<'_, '_>| {
            continued_column(cx.context(), cx.position(), closer, || cx.base_indent())
        });
        rule
    })
}

fn continued_column(
    context: &IndentContext<'_>,
    position: usize,
    closer: u16,
    base_indent: impl FnOnce() -> Option<usize>,
) -> Option<usize> {
    let text = context.text_after_pos(position, Assoc::After)?;
    let first = text.into_iter().find(|&unit| !is_indent_whitespace(unit));
    Some(base_indent()?.saturating_add(if first == Some(closer) {
        0
    } else {
        context.unit()
    }))
}

pub(super) fn indent_from(
    node: Option<JsonUnitNode<'_>>,
    context: &IndentContext<'_>,
    position: usize,
) -> Option<usize> {
    for node in std::iter::successors(node, |node| node.parent()) {
        let cx = JsonUnitIndentContext {
            node,
            context,
            position,
        };
        if let Some(Some(strategy)) = node.node_type().prop(&UNIT_INDENT) {
            return strategy(&cx);
        }
        let mut children = node.children();
        let Some(open) = children.next() else {
            continue;
        };
        let Some(closers) = open.node_type().prop(&CLOSED_BY) else {
            continue;
        };
        let last = node.children().next_back();
        let options = context.options();
        let use_closer =
            !(options.simulate_double_break && options.simulate_break == Some(position));
        let closes = use_closer
            && last.is_some_and(|last| {
                closers.iter().any(|name| name == last.node_type().name())
                    && cx
                        .first_non_space()
                        .is_some_and(|(at, _)| at == last.range().start)
            });
        let start = open.range().start;
        let text = context.state().text();
        let open_line = text.line_at(start)?.range;
        let line_end = options
            .simulate_break
            .filter(|&at| at > open_line.start)
            .map_or(open_line.end, |at| at.min(open_line.end));
        let end = open.range().end;
        // Like childAfter(open.to), alignment can use the closer itself.
        if children
            .find(|child| child.range().end > end && !child.node_type().is_skipped())
            .is_some_and(|child| child.range().start < line_end)
        {
            let spaces = text
                .iter_units(end..open_line.end)
                .ok()?
                .take_while(|&unit| unit == 0x20)
                .count();
            let column = context.column(if closes { start } else { end + spaces }, Assoc::After)?;
            return usize::try_from(column).ok();
        }
        return Some(
            cx.base_indent()?
                .saturating_add(if closes { 0 } else { context.unit() }),
        );
    }
    Some(0)
}
