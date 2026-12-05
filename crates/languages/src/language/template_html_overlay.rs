use std::ops::Range;

use crate::{Assoc, utf16::Text};

use super::{
    html::{HtmlLanguage, HtmlUnitMount, SparseHtml},
    lezer::{ParseError, SyntaxNode, SyntaxTree},
};

/// HTML syntax over the plain and raw text of a lossless template.
/// Template gaps are not parsed. They still count toward node offsets.
/// Inspect this tree separately from the outer template tree.
#[derive(Debug)]
pub struct TemplateHtmlOverlay(pub(super) SparseHtml);

impl TemplateHtmlOverlay {
    pub(super) fn parse(
        outer: &SyntaxTree,
        text: &Text,
        units: &[u16],
        base: &HtmlLanguage,
    ) -> Result<Option<Self>, ParseError> {
        let mut ranges: Vec<Range<usize>> = Vec::new();
        let mut pending = vec![outer.root()];
        while let Some(node) = pending.pop() {
            // Both stock wrappers visit descendants of the template root and
            // merge adjacent nonempty Text and RawText nodes. In Liquid, this
            // includes text inside a table directive, not its tag expressions.
            if matches!(node.name(), "Text" | "RawText") {
                let range = node.range();
                if !range.is_empty() {
                    if let Some(last) = ranges.last_mut().filter(|last| last.end == range.start) {
                        last.end = range.end;
                    } else {
                        ranges.push(range);
                    }
                }
            }
            pending.extend(node.children().rev());
        }
        Ok(base.parse_sparse(text, units, ranges)?.map(Self))
    }

    /// The nonempty, merged ranges sent to the HTML parser, in document UTF-16 units.
    pub fn included_ranges(&self) -> &[Range<usize>] {
        &self.0.ranges
    }

    /// The HTML tree without child mounts. Position zero is the start of the
    /// first included range. Positions include gaps.
    pub fn tree(&self) -> &SyntaxTree {
        &self.0.tree
    }

    /// Borrow the root and its descendants in document UTF-16 coordinates.
    pub fn root_in_source(&self) -> SyntaxNode<'_> {
        self.0.root()
    }

    /// Stock CSS and script mounts in document order.
    pub fn mounts(&self) -> &[HtmlUnitMount] {
        &self.0.mounts
    }

    pub(super) fn contains(&self, position: usize, side: Assoc) -> bool {
        self.0.contains(position, Some(side))
    }

    /// Intersect a document range with the included ranges, in source order.
    /// Pass a range from [`Self::root_in_source`] or one of its descendants.
    /// Empty ranges and template gaps contribute no pieces. A piece can start or
    /// end between two surrogate units.
    pub fn source_ranges(&self, range: Range<usize>) -> impl Iterator<Item = Range<usize>> + '_ {
        let first = self
            .0
            .ranges
            .partition_point(|part| part.end <= range.start);
        self.0.ranges[first..]
            .iter()
            .take_while(move |part| part.start < range.end)
            .filter_map(move |part| {
                let from = range.start.max(part.start);
                let to = range.end.min(part.end);
                (from < to).then_some(from..to)
            })
    }
}
