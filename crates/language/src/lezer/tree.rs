use std::{ops::Range, sync::Arc};

use codemirror_syntax as runtime;

use crate::{HighlightContext, LanguageId};

use super::{NodeProp, NodeType, NodeTypes};
use runtime::ReuseStats;

#[derive(Debug)]
struct Config {
    language: Option<LanguageId>,
    rows: NodeTypes,
    fragments: Vec<FragmentRows>,
}

#[derive(Debug)]
struct FragmentRows {
    rows: NodeTypes,
    records: Range<usize>,
}

/// A packed leaf without a grammar row. The pin stops named traversal here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownPackedType {
    pub term: u16,
    pub range: Range<usize>,
}

impl std::fmt::Display for UnknownPackedType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "unknown packed grammar term {} at {:?}",
            self.term, self.range
        )
    }
}
impl std::error::Error for UnknownPackedType {}

/// An owned syntax tree. It does not borrow the parser or the input text.
#[derive(Debug)]
pub struct SyntaxTree {
    raw: runtime::SyntaxTree,
    config: Option<Config>,
    values: runtime::NodeValues,
}

impl SyntaxTree {
    pub fn from_raw(raw: runtime::SyntaxTree) -> Self {
        Self {
            raw,
            config: None,
            values: Default::default(),
        }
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
            fragments: Vec::new(),
        });
        self
    }

    /// Apply the property rows carried by verified physical fragments.
    #[doc(hidden)]
    pub fn with_physical_rows(mut self) -> Self {
        let cfg = self.config.as_mut().expect("configured tree");
        self.raw.visit_physical_rows::<NodeTypes>(|records, rows| {
            if cfg.rows.same_set(rows) {
                return;
            }
            if let Some(last) = cfg.fragments.last_mut()
                && last.records.end == records.start
                && last.rows.same_set(rows)
            {
                last.records.end = records.end;
            } else {
                cfg.fragments.push(FragmentRows {
                    records,
                    rows: rows.clone(),
                });
            }
        });
        self
    }

    /// Keep the node set of physical records imported from one other tree.
    #[doc(hidden)]
    pub fn with_fragment_rows(mut self, rows: NodeTypes, records: Vec<Range<usize>>) -> Self {
        let cfg = self.config.as_mut().expect("configured tree");
        cfg.fragments = records
            .into_iter()
            .map(|records| FragmentRows {
                rows: rows.clone(),
                records,
            })
            .collect();
        self
    }

    /// Copy the effective node sets of an ordered run of shared arena records.
    /// Imported records can themselves come from an older publication.
    #[doc(hidden)]
    pub fn copy_fragment_rows(&mut self, donor: &Self, old: Range<usize>, start: usize) {
        let cfg = self.config.as_mut().expect("configured tree");
        let src = donor.config.as_ref().expect("configured donor");
        let mut push = |rows: &NodeTypes, a: usize, b: usize| {
            if a < b && !cfg.rows.same_set(rows) {
                let records = start + (a - old.start)..start + (b - old.start);
                cfg.fragments.push(FragmentRows {
                    records,
                    rows: rows.clone(),
                });
            }
        };
        let mut at = old.start;
        let i = src.fragments.partition_point(|r| r.records.end <= at);
        for r in src.fragments[i..]
            .iter()
            .take_while(|r| r.records.start < old.end)
        {
            push(&src.rows, at, r.records.start);
            let end = old.end.min(r.records.end);
            push(&r.rows, at.max(r.records.start), end);
            at = end;
        }
        push(&src.rows, at, old.end);
    }

    /// Attach grammar properties without assigning an editor language scope.
    pub fn with_grammar_rows(mut self, rows: NodeTypes) -> Self {
        self.config = Some(Config {
            language: None,
            rows,
            fragments: Vec::new(),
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
        self.values = Default::default();
        self.raw.project_glr_ranges(original_byte)
    }

    pub fn move_preceding_children(
        &mut self,
        mut destination: impl for<'a> FnMut(SyntaxNode<'a>, SyntaxNode<'a>) -> Option<SyntaxNode<'a>>,
    ) {
        // YAML adjusts the raw tree before installing any editor services.
        assert!(self.config.is_none());
        self.values = Default::default();
        self.raw.move_preceding_children(|previous, next| {
            let wrap = |raw| SyntaxNode {
                raw,
                owner: None,
                origin: 0,
            };
            destination(wrap(previous), wrap(next)).map(|node| node.raw)
        });
    }

    /// Visit named nodes in preorder. A flat tree buffer can contain a
    /// lookahead word instead of a grammar term. Stop at that word and
    /// identify it rather than treating it as a node or raising a panic.
    pub fn try_visit<'a>(
        &'a self,
        mut enter: impl FnMut(SyntaxNode<'a>),
    ) -> Result<(), UnknownPackedType> {
        let fault = self.raw.packed_type_fault();
        let mut pending = vec![self.root()];
        for _ in 0..fault.as_ref().map_or(usize::MAX, |(n, _, _)| *n) {
            let Some(node) = pending.pop() else { break };
            enter(node);
            pending.extend(node.children().rev());
        }
        match fault {
            Some((_, term, range)) => Err(UnknownPackedType { term, range }),
            None => Ok(()),
        }
    }

    /// The root covers the entire input, including skipped text.
    pub fn root(&self) -> SyntaxNode<'_> {
        SyntaxNode {
            raw: self.raw.root(),
            owner: Some(self),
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
    owner: Option<&'a SyntaxTree>,
    origin: usize,
}

impl<'a> SyntaxNode<'a> {
    /// Cache a placement-independent service value on its physical Tree or
    /// packed row. Without physical storage, retain it on this publication.
    /// Use a distinct type for each service. The value must not own the tree.
    #[doc(hidden)]
    pub fn cached<T: Send + Sync + 'static>(self, build: impl FnOnce() -> T) -> Arc<T> {
        match self.owner {
            Some(tree) => self.raw.cached(&tree.values, build),
            None => Arc::new(build()), // An unpublished cursor during tree mutation.
        }
    }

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
        let cfg = self.owner?.config.as_ref()?;
        let id = self.raw.record_id();
        let i = cfg.fragments.partition_point(|r| r.records.end <= id);
        if let Some(r) = cfg.fragments.get(i).filter(|r| r.records.contains(&id)) {
            return r.rows.get(self.term());
        }
        cfg.rows.get(self.term())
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
        self.owner?.config.as_ref()?.language
    }
}
