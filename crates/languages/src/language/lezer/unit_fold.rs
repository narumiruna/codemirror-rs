use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc,
    language::{
        fold::fold_on_line, utf16::FoldSyntax,
        yaml::frontmatter_language::utf16::YamlUnitFrontmatter,
    },
    utf16::EditorState,
};

use super::{NodeProp, SyntaxNode, SyntaxTree, UnitNode};

/// A fold rule for an LR node and its lossless editor state.
/// Node ranges and the returned half-open range use document UTF-16 positions,
/// including in a direct YAML front matter mount. Return `None` for no proposal.
pub type LrUnitFold =
    Arc<dyn Fn(SyntaxNode<'_>, &EditorState) -> Option<Range<usize>> + Send + Sync>;

/// The fold rule for a verified LR row in a lossless editor.
/// An explicit `None` removes the rule. This does not change the byte [`super::FOLD`]
/// or the separate JSON unit property.
pub static UNIT_FOLD: LazyLock<NodeProp<Option<LrUnitFold>>> = LazyLock::new(NodeProp::new);

pub(in crate::language) fn stock_unit_fold() -> LrUnitFold {
    static INSIDE: LazyLock<LrUnitFold> = LazyLock::new(|| {
        Arc::new(|node, _| {
            let mut children = node.children();
            let first = children.next()?;
            let last = children.next_back()?;
            let from = first.range().end;
            let to = last.range().start;
            (from < to).then(|| {
                from..if last.is_error() {
                    node.range().end
                } else {
                    to
                }
            })
        })
    });
    INSIDE.clone()
}

pub(in crate::language) fn stock_unit_comment_fold() -> LrUnitFold {
    static COMMENT: LazyLock<LrUnitFold> = LazyLock::new(|| {
        Arc::new(|node, _| {
            // The pinned comment fold subtracts two units at both ends, even in recovery.
            let range = node.range();
            Some(range.start + 2..range.end.checked_sub(2)?)
        })
    });
    COMMENT.clone()
}

pub(in crate::language) fn fold_unit_tree(
    tree: &SyntaxTree,
    state: &EditorState,
    line: Range<usize>,
    complete: bool,
    text_len: usize,
) -> Option<Range<usize>> {
    fold_unit_node(
        UnitNode::unmounted(tree.root()),
        state,
        line,
        complete,
        text_len,
    )
}

impl FoldSyntax for YamlUnitFrontmatter {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        // The wrapper has no fold rules. Enter only the direct mount on the
        // right of the line end, without requiring the line start to be in it.
        let mount = self.mount_at(line.end, Assoc::After)?;
        let root = mount.tree.root_at(mount.range.start)?;
        fold_unit_node(
            UnitNode::unmounted(root),
            state,
            line,
            self.wrapper.root().range().end == state.text().len(),
            state.text().len(),
        )
    }
}

pub(in crate::language) fn fold_unit_node(
    root: UnitNode<'_>,
    state: &EditorState,
    line: Range<usize>,
    complete: bool,
    text_len: usize,
) -> Option<Range<usize>> {
    let tree_end = root.range().end;
    if line.start > line.end || line.end > tree_end {
        return None;
    }
    let stack = root.stack_at(line.end, Some(Assoc::After));
    fold_on_line(stack.into_iter(), line, UnitNode::range, |node| {
        let node = node.absolute();
        // A complete tree keeps its recovery rules. An unfinished node
        // near the edge of a partial tree cannot propose a fold.
        let end = node.range().end;
        if !complete
            && tree_end != text_len
            && end.saturating_add(50) >= tree_end
            && node
                .children()
                .next_back()
                .is_some_and(|last| last.is_error() && last.range().end == end)
        {
            return None;
        }
        let fold = node.prop(&UNIT_FOLD)?.as_ref()?;
        fold(node, state).filter(|range| range.end <= state.text().len())
    })
}
