use std::{
    cell::Cell,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc,
    language::{
        template_units::TemplateUnitSyntax,
        utf16::{IndentContext, IndentSyntax, is_indent_whitespace},
        yaml::frontmatter_language::utf16::YamlUnitFrontmatter,
    },
};

use super::{CLOSED_BY, NodeProp, SyntaxNode, SyntaxTree, UnitNode};

const STRATEGY_LIMIT: usize = 64;

/// An indentation rule for a lossless LR node. Ranges and query positions use
/// document UTF-16 units, including in a direct YAML front matter mount.
/// Return `None` to stop without a column, or call
/// [`LrUnitIndentContext::continue_indentation`] to consult ancestors.
pub type LrUnitIndent = Arc<dyn Fn(&LrUnitIndentContext<'_, '_>) -> Option<usize> + Send + Sync>;

/// The indentation rule for a verified LR row in a lossless editor.
/// Setting the property to `None` restores the default delimiter or ancestor
/// rule. This does not affect byte [`super::INDENT`] or JSON unit rules.
pub static UNIT_INDENT: LazyLock<NodeProp<Option<LrUnitIndent>>> = LazyLock::new(NodeProp::new);

/// The current Lezer node and indentation query. All positions are UTF-16 units.
pub struct LrUnitIndentContext<'a, 'state> {
    tree: IndentTree<'a>,
    path: &'a [SyntaxNode<'a>],
    context: &'a IndentContext<'state>,
    position: usize,
    remaining: &'a Cell<usize>,
}

impl<'a, 'state> LrUnitIndentContext<'a, 'state> {
    pub fn node(&self) -> SyntaxNode<'a> {
        *self.path.last().expect("a rule has a node")
    }

    pub fn context(&self) -> &'a IndentContext<'state> {
        self.context
    }

    pub fn position(&self) -> usize {
        self.position
    }

    /// Indentation at the node's reference line, with overrides applied.
    /// If an earlier node covers the line start, try that node's line instead.
    pub fn base_indent(&self) -> Option<usize> {
        self.base_indent_for(self.node())
    }

    pub(in crate::language) fn base_indent_for(&self, node: SyntaxNode<'_>) -> Option<usize> {
        let text = self.context.state().text();
        let start = node.range().start;
        let mut reference = text.line_at(start)?.range.start;
        loop {
            let mut at_break = self.tree.root.range();
            let path = std::iter::successors(Some(self.tree.root), |node| {
                node.enter_child(reference, None)
            });
            for node in path.skip(1) {
                let range = node.range();
                if range.start != at_break.start {
                    at_break = range;
                }
            }
            if at_break.end > start || at_break.start >= reference {
                return self.context.line_indent(reference, Assoc::After);
            }
            reference = text.line_at(at_break.start)?.range.start;
        }
    }

    /// Ask ancestors for indentation with the same query options. At most
    /// 64 custom strategies run per query, including repeated continuations.
    pub fn continue_indentation(&self) -> Option<usize> {
        self.indent_from(&self.path[..self.path.len() - 1])
    }

    fn indent_from(&self, mut path: &'a [SyntaxNode<'a>]) -> Option<usize> {
        while let Some((&node, ancestors)) = path.split_last() {
            let cx = Self { path, ..*self };
            if let Some(Some(strategy)) = node.prop(&UNIT_INDENT) {
                self.remaining.set(self.remaining.get().checked_sub(1)?);
                return strategy(&cx);
            }
            if let Some(open) = node.children().next()
                && let Some(closers) = open.prop(&CLOSED_BY)
            {
                return cx.delimited(node, open, closers);
            }
            // The host root supplies zero even if another overlay branch
            // follows it in the stack. The branch root is not the host root.
            if self.tree.root.is_disjoint_overlay_host()
                && node.same_tree(self.tree.root.syntax())
                && node.node_type().is_some_and(super::NodeType::is_top)
            {
                return Some(0);
            }
            path = ancestors;
        }
        self.tree.fallback
    }

    fn delimited(
        &self,
        node: SyntaxNode<'_>,
        open: SyntaxNode<'_>,
        closers: &[String],
    ) -> Option<usize> {
        let context = self.context;
        let pos = self.position;
        let after = context.text_after_pos(pos, Assoc::After)?;
        let space = after
            .iter()
            .take_while(|&&unit| is_indent_whitespace(unit))
            .count();
        let options = context.options();
        let closed = !(options.simulate_double_break && options.simulate_break == Some(pos))
            && node.children().next_back().is_some_and(|last| {
                last.range().start == pos + space && closers.iter().any(|name| name == last.name())
            });
        self.delimited_indent(open, closed)
    }

    pub(in crate::language) fn delimited_indent(
        &self,
        open: SyntaxNode<'_>,
        closed: bool,
    ) -> Option<usize> {
        let node = self.node();
        let open = open.range();
        let context = self.context;
        let options = context.options();
        let text = context.state().text();
        let line = text.line_at(open.start)?.range;
        let line_end = options
            .simulate_break
            .filter(|&at| at > line.start)
            .map_or(line.end, |at| at.min(line.end));
        // The pin tests childAfter(open.to). A closer on the opening line
        // can itself supply alignment: the JS child wrappers are distinct.
        if node
            .children()
            .find(|child| {
                child.range().end > open.end
                    && child.node_type().is_some_and(|row| !row.is_skipped())
            })
            .is_some_and(|next| next.range().start < line_end)
        {
            let at = if closed {
                open.start
            } else {
                open.end
                    + text
                        .iter_units(open.end..line.end)
                        .ok()?
                        .take_while(|&unit| unit == 0x20)
                        .count()
            };
            // An override can make the alignment negative. The service can
            // report only nonnegative columns.
            return usize::try_from(context.column(at, Assoc::After)?).ok();
        }
        Some(
            self.base_indent()?
                .saturating_add(if closed { 0 } else { context.unit() }),
        )
    }
}

#[derive(Clone, Copy)]
struct IndentTree<'a> {
    root: UnitNode<'a>,
    fallback: Option<usize>,
}

impl<'a> IndentTree<'a> {
    fn path_at(self, pos: usize) -> Vec<UnitNode<'a>> {
        let mut stack = self.root.stack_at(pos, None);
        stack.reverse();
        stack
    }

    fn indentation(
        self,
        context: &IndentContext<'_>,
        position: usize,
        template_overlay: bool,
    ) -> Option<usize> {
        if position > context.state().text().len() {
            return None;
        }
        let mut path = self.path_at(position);
        if template_overlay {
            // The unfinished-node scan starts in the branch selected from
            // the left, even when the neutral stack starts in the other branch.
            let left = self
                .root
                .overlay_at(position, Some(Assoc::Before))
                .unwrap_or(self.root);
            let mut branch: Vec<_> =
                std::iter::successors(Some(left), |node| node.enter_child(position, None))
                    .collect();
            extend_unfinished(&mut branch, position);
            let first = *path.last()?;
            let range = first.range();
            let extra: Vec<_> = branch
                .into_iter()
                .rev()
                .take_while(|node| {
                    let next = node.range();
                    next.start >= range.start
                        && next.end <= range.end
                        && !(next.start == range.start
                            && node.syntax().same_tree(first.syntax())
                            && node.syntax().term() == first.syntax().term())
                })
                .collect();
            path.extend(extra.into_iter().rev());
        } else {
            extend_unfinished(&mut path, position);
        }
        self.indent_path(path, context, position)
    }

    fn indent_path(
        self,
        path: Vec<UnitNode<'a>>,
        context: &IndentContext<'_>,
        position: usize,
    ) -> Option<usize> {
        let path: Vec<_> = path.into_iter().map(UnitNode::absolute).collect();
        let cx = LrUnitIndentContext {
            tree: self,
            path: &path,
            context,
            position,
            remaining: &Cell::new(STRATEGY_LIMIT),
        };
        cx.indent_from(&path)
    }

    fn bracket_gap(self, pos: usize) -> Option<Range<usize>> {
        let node = *self.path_at(pos).last()?;
        let before = node
            .children()
            .rev()
            .find(|child| child.range().start < pos)?;
        let after = node.children().find(|child| child.range().end > pos)?;
        let gap = before.range().end..after.range().start;
        let mates = before.syntax().prop(&CLOSED_BY)?;
        (gap.start <= pos
            && pos <= gap.end
            && mates.iter().any(|name| name == after.syntax().name()))
        .then_some(gap)
    }
}

// Follow the left descendants only as far as the last trailing error.
fn extend_unfinished(path: &mut Vec<UnitNode<'_>>, position: usize) {
    let mut scan = path.last().and_then(|node| {
        node.children()
            .rev()
            .find(|child| child.range().start < position)
    });
    let mut unfinished = path.len();
    while let Some(node) = scan {
        let mut children = node.children().rev();
        let Some(last) = children
            .next()
            .filter(|last| last.range().end == node.range().end)
        else {
            break;
        };
        path.push(node);
        if last.syntax().is_error() && last.range().is_empty() {
            unfinished = path.len();
            scan = children.next();
        } else {
            scan = Some(last);
        }
    }
    path.truncate(unfinished);
}

impl IndentSyntax for YamlUnitFrontmatter {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        (position <= self.wrapper.root().range().end).then_some(())?;
        indent_node(UnitNode::frontmatter(self), context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        node_bracket_gap(UnitNode::frontmatter(self), position)
    }
}

pub(in crate::language) fn indentation(
    tree: &SyntaxTree,
    context: &IndentContext<'_>,
    position: usize,
) -> Option<usize> {
    indent_node(UnitNode::unmounted(tree.root()), context, position)
}

pub(in crate::language) fn indent_node(
    root: UnitNode<'_>,
    context: &IndentContext<'_>,
    position: usize,
) -> Option<usize> {
    IndentTree {
        root,
        fallback: Some(0),
    }
    .indentation(context, position, false)
}

pub(in crate::language) fn indent_markdown_overlay(
    root: UnitNode<'_>,
    context: &IndentContext<'_>,
    position: usize,
    recover_from_left: bool,
) -> Option<usize> {
    // The Markdown Document rule supplies no column when a mounted path
    // has no indentation strategy.
    let tree = IndentTree {
        root,
        fallback: None,
    };
    let path = if recover_from_left {
        let mut path = tree.path_at(position);
        extend_unfinished(&mut path, position);
        path
    } else {
        // A branch added from the outer Markdown stack resolves without
        // entering attribute overlays. Whole body mounts are still children.
        std::iter::successors(Some(root), |node| node.enter_child(position, None)).collect()
    };
    tree.indent_path(path, context, position)
}

pub(in crate::language) fn indent_template(
    template: &TemplateUnitSyntax,
    context: &IndentContext<'_>,
    position: usize,
) -> Option<usize> {
    IndentTree {
        root: UnitNode::template(template),
        fallback: Some(0),
    }
    .indentation(context, position, template.base_overlay().is_some())
}

pub(in crate::language) fn bracket_gap(tree: &SyntaxTree, pos: usize) -> Option<Range<usize>> {
    node_bracket_gap(UnitNode::unmounted(tree.root()), pos)
}

pub(in crate::language) fn node_bracket_gap(
    root: UnitNode<'_>,
    pos: usize,
) -> Option<Range<usize>> {
    IndentTree {
        root,
        fallback: Some(0),
    }
    .bracket_gap(pos)
}
