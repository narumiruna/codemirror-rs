use crate::{
    Assoc, EditError, Transaction,
    commands::logical::{ParentQuery, ParentResolution, choose_parent, resolve_parent},
    language::{
        angular::angular_syntax_utf16,
        markdown::{MarkdownUnitNode, markdown_syntax_utf16},
        unit_language::{self, UnitSyntax},
        utf16::{BracketConfig, is_indent_whitespace, match_brackets},
        yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16,
    },
    utf16::{ChangeSet, EditorSelection, EditorState, TransactionPlan},
};

use std::ops::Range;

use super::{CLOSED_BY, OPENED_BY, SyntaxNode, SyntaxTree, UnitNode};

/// Move each caret or range head through published LR or Markdown syntax.
/// The host translates left or right to `direction` using the main head's text
/// direction. A range does not collapse before syntax motion.
pub fn cursor_lr_syntax_utf16(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    syntax_motion(state, direction, false)
}

/// Extend each range through published LR or Markdown syntax. An undirected
/// range extends toward `direction`.
pub fn select_lr_syntax_utf16(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    syntax_motion(state, direction, true)
}

fn syntax_motion(
    state: &EditorState,
    direction: Assoc,
    extend: bool,
) -> Result<Option<TransactionPlan>, EditError> {
    let wrapper = yaml_frontmatter_syntax_utf16(state)?;
    let angular = angular_syntax_utf16(state)?;
    let syntax = unit_language::syntax(state)?;
    let markdown = markdown_syntax_utf16(state)?;
    let root = if let Some(wrapper) = &wrapper {
        Some(UnitNode::frontmatter(wrapper))
    } else if let Some(angular) = &angular {
        Some(UnitNode::angular(angular))
    } else {
        syntax.as_ref().map(UnitSyntax::unit_root)
    };
    let forward = direction == Assoc::After;
    let assoc = Some(if forward { Assoc::Before } else { Assoc::After });
    let before = state.selection();
    let mut ranges = Vec::with_capacity(before.ranges().len());
    for range in before.ranges() {
        let (mut anchor, mut head) = (range.anchor(), range.head());
        if extend && range.undirectional() && (head >= anchor) != forward {
            std::mem::swap(&mut anchor, &mut head);
        }
        // The pin's empty tree ends at zero, even in a nonempty document.
        let target = if let Some(root) = root {
            syntax_target(state, root, head, direction)?
        } else if let Some(markdown) = &markdown {
            // Neutral resolution must start inside an included range to
            // enter an overlay. Later steps stay in that tree.
            match markdown.mounted_root_at(head, None) {
                Some(root) => syntax_target(state, root, head, direction)?,
                None => syntax_target(state, markdown.root(), head, direction)?,
            }
        } else {
            0
        };
        ranges.push(EditorSelection::range(
            if extend { anchor } else { target },
            target,
            None,
            None,
            assoc,
        ));
    }
    selection_plan(
        state,
        EditorSelection::new(ranges, before.main_index())?,
        !extend,
    )
}

trait MotionNode: Copy {
    fn range(self) -> Range<usize>;
    fn enter(self, position: usize) -> Option<Self>;
    fn children(self) -> impl DoubleEndedIterator<Item = Self>;
    fn has_bracket_role(self, forward: bool) -> bool;
}

impl MotionNode for UnitNode<'_> {
    fn range(self) -> Range<usize> {
        self.range()
    }

    fn enter(self, position: usize) -> Option<Self> {
        self.enter(position, None)
    }

    fn children(self) -> impl DoubleEndedIterator<Item = Self> {
        self.children()
    }

    fn has_bracket_role(self, forward: bool) -> bool {
        self.syntax()
            .prop(if forward { &CLOSED_BY } else { &OPENED_BY })
            .is_some()
    }
}

impl MotionNode for MarkdownUnitNode<'_> {
    fn range(self) -> Range<usize> {
        self.range()
    }

    fn enter(self, position: usize) -> Option<Self> {
        self.children().find(|node| {
            let span = node.range();
            span.start < position && position < span.end
        })
    }

    fn children(self) -> impl DoubleEndedIterator<Item = Self> {
        self.children()
    }

    fn has_bracket_role(self, _forward: bool) -> bool {
        false
    }
}

fn syntax_target(
    state: &EditorState,
    mut node: impl MotionNode,
    head: usize,
    direction: Assoc,
) -> Result<usize, EditError> {
    while let Some(child) = node.enter(head) {
        node = child;
    }
    let forward = direction == Assoc::After;
    let mut at = head;
    let mut children = node.children();
    while let Some(child) = if forward {
        children.next()
    } else {
        children.next_back()
    } {
        let range = child.range();
        if (forward && range.end <= at) || (!forward && range.start >= at) {
            continue;
        }
        if child.has_bracket_role(forward)
            || range.len() > 2
            || child.children().next().is_some()
            || (!range.is_empty()
                && state
                    .slice_doc(range.clone())?
                    .into_iter()
                    .any(|unit| !is_indent_whitespace(unit) && !matches!(unit, 44 | 46 | 59 | 58)))
        {
            node = child;
            children = node.children();
        } else {
            at = if forward { range.end } else { range.start };
        }
    }
    let range = node.range();
    if node.has_bracket_role(forward)
        && let Some(found) = match_brackets(
            state,
            if forward { range.start } else { range.end },
            direction,
            BracketConfig::default(),
        )?
        && found.matched
        && let Some(mate) = found.end
    {
        return Ok(if forward { mate.end } else { mate.start });
    }
    Ok(if forward { range.end } else { range.start })
}

/// Expand each selection to a larger non-root node of the active lossless LR
/// syntax, including verified direct mounts and disjoint overlays. Viewport
/// attachments use only published syntax. Unchanged selections return `None`.
pub fn select_lr_parent_syntax_utf16(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    if let Some(wrapper) = yaml_frontmatter_syntax_utf16(state)? {
        return select_mounted_parent(state, UnitNode::frontmatter(&wrapper));
    }
    if let Some(angular) = angular_syntax_utf16(state)? {
        return select_mounted_parent(state, UnitNode::angular(&angular));
    }
    match unit_language::syntax(state)? {
        Some(syntax @ (UnitSyntax::Html(_) | UnitSyntax::Vue(_))) => {
            select_mounted_parent(state, syntax.unit_root())
        }
        Some(UnitSyntax::Php(php)) if php.html().is_some() => {
            select_mounted_parent(state, UnitNode::php(&php))
        }
        Some(UnitSyntax::Template(template)) if template.html_overlay().is_some() => {
            select_mounted_parent(state, UnitNode::template(&template))
        }
        Some(syntax) => select_unit_parent_in_tree(state, syntax.tree()),
        None => Ok(None),
    }
}

pub(in crate::language) fn select_unit_parent_in_tree(
    state: &EditorState,
    tree: &SyntaxTree,
) -> Result<Option<TransactionPlan>, EditError> {
    select_unit_parent(state, tree.root(), SyntaxNode::range, SyntaxNode::children)
}

fn select_mounted_parent(
    state: &EditorState,
    root: UnitNode<'_>,
) -> Result<Option<TransactionPlan>, EditError> {
    select_unit_parent_by(state, |span, side| {
        let stack = root.parent_stack(span.start, side, span.is_empty());
        let leaf = stack.first().map(|node| node.range());
        let larger = stack[..stack.len() - 1]
            .iter()
            .map(|node| node.range())
            .find(|range| range.start <= span.start && range.end >= span.end && range != span);
        ParentResolution { leaf, larger }
    })
}

pub(in crate::language) fn select_unit_parent<N: Copy, I: IntoIterator<Item = N>>(
    state: &EditorState,
    root: N,
    node_range: impl Fn(N) -> Range<usize>,
    children: impl Fn(N) -> I,
) -> Result<Option<TransactionPlan>, EditError> {
    select_unit_parent_by(state, |span, side| {
        resolve_parent(
            root,
            ParentQuery {
                selection: span,
                at: span.start,
                side,
                include_root: false,
            },
            &node_range,
            &children,
            Some,
        )
    })
}

pub(in crate::language) fn select_unit_parent_by(
    state: &EditorState,
    resolve: impl Fn(&Range<usize>, Assoc) -> ParentResolution,
) -> Result<Option<TransactionPlan>, EditError> {
    let before = state.selection();
    let ranges = before
        .ranges()
        .iter()
        .map(|range| {
            let span = range.from()..range.to();
            choose_parent(&span, |side| resolve(&span, side)).map_or(*range, |parent| {
                EditorSelection::undirectional_range(parent.start, parent.end)
            })
        })
        .collect();
    selection_plan(
        state,
        EditorSelection::new(ranges, before.main_index())?,
        false,
    )
}

fn selection_plan(
    state: &EditorState,
    selection: EditorSelection,
    include_assoc: bool,
) -> Result<Option<TransactionPlan>, EditError> {
    if selection.equals(state.selection(), include_assoc) {
        return Ok(None);
    }
    Ok(Some(TransactionPlan {
        selection: Some(selection),
        annotations: vec![Transaction::user_event_annotation().of("select".into())],
        scroll_into_view: true,
        ..TransactionPlan::new(ChangeSet::of(state.text().len(), [])?)
    }))
}
