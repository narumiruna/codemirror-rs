use std::ops::Range;

use codemirror_syntax as runtime;

use crate::{HighlightContext, LanguageId};

use super::{NodeProp, NodeType, NodeTypes};
use runtime::ReuseStats;

#[derive(Debug)]
struct Config {
    language: Option<LanguageId>,
    rows: NodeTypes,
}

/// An owned syntax tree. It does not borrow the parser or the input text.
#[derive(Debug)]
pub struct SyntaxTree {
    raw: runtime::SyntaxTree,
    config: Option<Config>,
}

impl SyntaxTree {
    pub fn from_raw(raw: runtime::SyntaxTree) -> Self {
        Self { raw, config: None }
    }

    pub fn raw(&self) -> &runtime::SyntaxTree {
        &self.raw
    }

    #[doc(hidden)]
    pub fn cold_mount_lookup(
        &self,
        anchors: &[SyntaxNode<'_>],
    ) -> Option<runtime::ColdMountLookup> {
        let anchors = anchors.iter().map(|anchor| anchor.raw).collect::<Vec<_>>();
        self.raw.cold_mount_lookup(&anchors)
    }

    #[doc(hidden)]
    pub fn cold_mount_lookup_with_after(
        &self,
        anchors: &[SyntaxNode<'_>],
    ) -> Option<runtime::ColdMountLookup> {
        let anchors = anchors.iter().map(|anchor| anchor.raw).collect::<Vec<_>>();
        self.raw.cold_mount_lookup_with_after(&anchors)
    }

    #[doc(hidden)]
    pub fn cold_mount_lookup_in_phases(
        &self,
        anchors: &[SyntaxNode<'_>],
        second_phase: usize,
    ) -> Option<runtime::ColdMountLookup> {
        let anchors = anchors.iter().map(|anchor| anchor.raw).collect::<Vec<_>>();
        self.raw.cold_mount_lookup_in_phases(&anchors, second_phase)
    }

    #[doc(hidden)]
    pub fn discard_cold_layout(&mut self) {
        self.raw.discard_cold_layout();
    }

    pub fn with_node_types(mut self, language: impl Into<LanguageId>, rows: NodeTypes) -> Self {
        self.config = Some(Config {
            language: Some(language.into()),
            rows,
        });
        self
    }

    /// Attach grammar properties without assigning an editor language scope.
    pub fn with_grammar_rows(mut self, rows: NodeTypes) -> Self {
        self.config = Some(Config {
            language: None,
            rows,
        });
        self
    }

    pub fn configured_node_types(&self) -> Option<&NodeTypes> {
        Some(&self.config.as_ref()?.rows)
    }

    /// Return the exact root scope of a configured tree.
    pub fn highlight_context(&self) -> Option<HighlightContext> {
        let root = self.root();
        let language = root.language_id()?;
        let row = root.node_type()?;
        row.is_top().then(|| {
            HighlightContext::new(language)
                .with_root(row.id(), row.data_facet().map(crate::LanguageFacet::id))
        })
    }

    pub fn has_incremental_state(&self) -> bool {
        self.raw.has_incremental_state()
    }

    /// Report prefix checkpoint reuse in the published tree. If strict
    /// parsing failed and recovery built this tree, both values are zero.
    pub fn reuse_stats(&self) -> ReuseStats {
        self.raw.reuse_stats()
    }

    /// Count the token/action decisions reused from a shifted suffix, not
    /// including shared syntax nodes or skipped LR transitions.
    pub fn reused_suffix_actions(&self) -> usize {
        self.raw.reused_suffix_actions()
    }

    pub fn project_glr_ranges(&mut self, original_byte: impl Fn(usize) -> usize) -> usize {
        self.raw.project_glr_ranges(original_byte)
    }

    pub fn move_preceding_children(
        &mut self,
        mut destination: impl for<'a> FnMut(SyntaxNode<'a>, SyntaxNode<'a>) -> Option<SyntaxNode<'a>>,
    ) {
        // YAML adjusts the raw tree before installing any editor services.
        assert!(self.config.is_none());
        self.raw.move_preceding_children(|previous, next| {
            let wrap = |raw| SyntaxNode {
                raw,
                config: &None,
                origin: 0,
            };
            destination(wrap(previous), wrap(next)).map(|node| node.raw)
        });
    }

    /// The root covers the entire input, including skipped text.
    pub fn root(&self) -> SyntaxNode<'_> {
        SyntaxNode {
            raw: self.raw.root(),
            config: &self.config,
            origin: 0,
        }
    }

    /// Borrow the tree with its ranges shifted to an origin in a containing
    /// document. Return `None` if the projected root end would overflow.
    #[doc(hidden)]
    pub fn root_at(&self, origin: usize) -> Option<SyntaxNode<'_>> {
        self.root().shifted(origin)
    }
}

/// A node in a [`SyntaxTree`].
#[derive(Clone, Copy, Debug)]
pub struct SyntaxNode<'a> {
    raw: runtime::SyntaxNode<'a>,
    config: &'a Option<Config>,
    origin: usize,
}

impl<'a> SyntaxNode<'a> {
    /// Test whether both nodes belong to the same syntax snapshot.
    pub fn same_tree(self, other: Self) -> bool {
        self.raw.same_tree(other.raw)
    }

    /// The grammar-local node ID.
    pub fn term(self) -> u16 {
        self.raw.term()
    }

    /// The grammar name for this node.
    pub fn name(self) -> &'a str {
        self.raw.name()
    }

    /// Return the grammar row if the parser attached metadata.
    pub fn node_type(self) -> Option<&'a NodeType> {
        self.config.as_ref()?.rows.get(self.term())
    }

    /// Read a node-type property by key identity.
    pub fn prop<T: 'static>(self, key: &NodeProp<T>) -> Option<&'a T> {
        self.node_type()?.prop(key)
    }

    /// Whether this node has the reserved Lezer error term (0).
    pub fn is_error(self) -> bool {
        self.raw.is_error()
    }

    /// Whether this node was published from a pinned cold tree buffer.
    #[doc(hidden)]
    pub fn is_packed(self) -> bool {
        self.raw.is_packed()
    }

    /// A range in the parser's input coordinates, shifted by the origin if set.
    /// Native editor trees use UTF-8 bytes; a lossless UTF-16 parse uses code units.
    pub fn range(self) -> Range<usize> {
        let range = self.raw.range();
        range.start + self.origin..range.end + self.origin
    }

    /// Shift this node and its descendants into containing document coordinates.
    #[doc(hidden)]
    pub fn shifted(self, offset: usize) -> Option<Self> {
        self.range().end.checked_add(offset)?;
        Some(Self {
            origin: self.origin + offset,
            ..self
        })
    }

    /// The direct children in source order, including named skipped nodes.
    pub fn children(self) -> impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'a {
        self.raw.children().map(move |raw| Self { raw, ..self })
    }

    /// The language identity configured for this tree.
    pub fn language_id(self) -> Option<LanguageId> {
        self.config.as_ref()?.language
    }
}
