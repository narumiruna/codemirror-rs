//! Immutable fragment publications from the stock Go parser. The context hash
//! is always zero: reusing a Tree preserves the *incoming* semicolon context.
use std::{ops::Range, sync::Arc};

use super::{SyntaxNode, SyntaxTree, cold::wast::PhysicalFragments};
use crate::Parser;

pub(crate) type Gap = (Range<usize>, Range<usize>);

#[derive(Clone, Default)]
pub struct GoBodyFragments(Option<Arc<Publication>>);

struct Publication {
    parser: &'static Parser,
    strict: bool,
    len: usize,
    fragments: PhysicalFragments,
}

impl GoBodyFragments {
    #[doc(hidden)]
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// Map all retained editions together, in the order used by TreeFragment.applyChanges.
    #[doc(hidden)]
    pub fn apply_changes(&self, len: usize, gaps: impl Iterator<Item = Gap>) -> Self {
        let Some(p) = &self.0 else {
            return Self::default();
        };
        Self::published(
            p.parser,
            p.strict,
            len,
            p.fragments.apply_changes(gaps, p.len, len),
        )
    }

    pub(crate) fn for_job(&self, parser: &Parser, strict: bool, len: usize) -> PhysicalFragments {
        self.0
            .as_ref()
            .filter(|p| std::ptr::eq(p.parser, parser) && p.strict == strict && p.len == len)
            .map_or_else(PhysicalFragments::default, |p| p.fragments.clone())
    }

    pub(crate) fn published(
        parser: &'static Parser,
        strict: bool,
        len: usize,
        fragments: PhysicalFragments,
    ) -> Self {
        Self((!fragments.is_empty()).then(|| {
            Arc::new(Publication {
                parser,
                strict,
                len,
                fragments,
            })
        }))
    }
}

impl SyntaxTree {
    /// Publish original byte coordinates without changing any frozen Go unit
    /// record. Only the independent GoBodyFragments can supply parser evidence.
    #[doc(hidden)]
    pub fn project_go_body_bytes(&mut self, byte: impl Fn(usize) -> usize) {
        assert!(
            self.root().name() == "SourceFile"
                && self.incremental.is_none()
                && self.go_byte_ranges.is_none()
        );
        self.cold_layout = None;
        self.wast = None;
        self.go_byte_ranges = Some(
            (0..self.nodes.len())
                .map(|id| {
                    let r = SyntaxNode { tree: self, id }.range();
                    byte(r.start)..byte(r.end)
                })
                .collect(),
        );
    }
}
