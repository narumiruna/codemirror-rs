use std::ops::Range;

use crate::Assoc;

use super::{
    super::lezer::{LrIndentContext, NodeType, StyledNode},
    YamlDocument, YamlNode,
};

#[derive(Clone, Copy)]
pub(in crate::language) struct YamlServiceNode<'a> {
    doc: &'a YamlDocument,
    node: &'a YamlNode,
}

impl<'a> YamlServiceNode<'a> {
    pub(super) fn root(doc: &'a YamlDocument) -> Option<Self> {
        doc.verified_tree.then(|| Self {
            doc,
            node: doc.root(),
        })
    }

    pub(in crate::language) fn parent(self) -> Option<Self> {
        let mut node = self.doc.root();
        let target = self.node.ordinal;
        if node.ordinal == target {
            return None;
        }
        loop {
            let children = node.children();
            let index = children
                .partition_point(|child| child.ordinal <= target)
                .checked_sub(1)?;
            if children[index].ordinal == target {
                return Some(Self { node, ..self });
            }
            node = &children[index];
        }
    }

    pub(in crate::language) fn children(
        self,
    ) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.node
            .children()
            .iter()
            .map(move |node| Self { node, ..self })
    }

    pub(in crate::language) fn name(self) -> &'static str {
        self.node.kind().name()
    }

    pub(in crate::language) fn same_tree(self, other: Self) -> bool {
        std::ptr::eq(self.doc, other.doc)
    }
}

pub(super) fn indent_stream(cx: &LrIndentContext<'_>) -> Option<usize> {
    let lines = cx.line_context();
    let at = lines.position();
    let inner = cx.node().resolve_before(at);
    stream_indentation(
        std::iter::successors(Some(inner), |node| node.parent())
            .map(|node| (node.name(), node.range(), node)),
        at,
        lines.unit(),
        |node| Some(node.children().next()?.range().start),
        |at| {
            lines
                .column(at, Assoc::After)
                .map(|value| value.max(0) as i128)
        },
        |at| lines.line_indent(at, Assoc::After),
        |node| cx.base_indent_for(node),
    )
}

pub(super) fn stream_indentation<'a, N>(
    nodes: impl Iterator<Item = (&'a str, Range<usize>, N)>,
    at: usize,
    unit: usize,
    first_child_start: impl Fn(N) -> Option<usize>,
    column: impl Fn(usize) -> Option<i128>,
    line_indent: impl Fn(usize) -> Option<usize>,
    base_indent: impl Fn(N) -> Option<usize>,
) -> Option<usize> {
    for (name, range, node) in nodes {
        match name {
            "BlockLiteralContent" if !range.is_empty() => return base_indent(node),
            "BlockLiteral" => return Some(base_indent(node)?.saturating_add(unit)),
            "BlockMapping" | "BlockSequence" => {
                return usize::try_from(column(first_child_start(node)?)?).ok();
            }
            "QuotedLiteral" => return None,
            "Literal" => {
                let column = column(range.start)?;
                let indent = line_indent(range.start)?;
                if column == indent as i128 {
                    return Some(indent);
                }
                if at < range.end {
                    return None;
                }
            }
            _ => {}
        }
    }
    None
}

impl<'a> StyledNode<'a> for YamlServiceNode<'a> {
    fn child(self, index: usize) -> Option<Self> {
        Some(Self {
            node: self.node.children().get(index)?,
            ..self
        })
    }

    fn range(self) -> Range<usize> {
        self.node.range()
    }

    fn name(self) -> &'a str {
        self.name()
    }

    fn node_type(self) -> Option<&'a NodeType> {
        self.doc.node_type(self.node.term()?)
    }
}
