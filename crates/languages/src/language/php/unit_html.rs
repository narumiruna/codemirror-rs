use std::ops::Range;

use crate::{
    Assoc,
    language::{
        html::{HtmlLanguage, HtmlUnitMount, SparseHtml},
        lezer::{ParseError, SyntaxNode, SyntaxTree},
    },
    utf16::Text,
};

/// One HTML overlay on the nonempty `Text` ranges of a PHP template.
/// All ranges count UTF-16 units, with one LF per stored break.
#[derive(Debug)]
pub struct PhpUnitHtml(pub(in crate::language) SparseHtml);

impl PhpUnitHtml {
    pub(super) fn parse(
        php: &SyntaxTree,
        text: &Text,
        source: &[u16],
        base: &HtmlLanguage,
    ) -> Result<Option<Self>, ParseError> {
        let mut ranges: Vec<Range<usize>> = Vec::new();
        let mut pending = vec![php.root()];
        while let Some(node) = pending.pop() {
            if node.name() != "Text" {
                pending.extend(node.children().rev());
                continue;
            }
            let range = node.range();
            if range.is_empty() {
                continue;
            }
            // parseMixed combines adjacent selections before starting the inner parser.
            if let Some(last) = ranges.last_mut().filter(|last| last.end == range.start) {
                last.end = range.end;
            } else {
                ranges.push(range);
            }
        }
        Ok(base.parse_sparse(text, source, ranges)?.map(Self))
    }

    /// Selected document ranges, in source order. Gaps belong to PHP.
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.0.ranges
    }

    /// The configured HTML tree. Its origin is the first selected range,
    /// and its node ranges can span unselected gaps. Use [`Self::root`] to
    /// query nodes in document coordinates.
    pub fn tree(&self) -> &SyntaxTree {
        &self.0.tree
    }

    /// The HTML root and its descendants in document coordinates.
    pub fn root(&self) -> SyntaxNode<'_> {
        self.0.root()
    }

    /// Stock CSS and script mounts in document order.
    pub fn mounts(&self) -> &[HtmlUnitMount] {
        &self.0.mounts
    }

    pub(in crate::language) fn contains(&self, position: usize, side: Option<Assoc>) -> bool {
        self.0.contains(position, side)
    }
}
