use std::{ops::Range, sync::LazyLock};

use crate::{
    Assoc,
    language::{
        html::{HtmlLanguage, HtmlOptions, HtmlUnitMount, SparseHtml, html_language},
        lezer::{ParseError, SyntaxNode, SyntaxTree, UnitNode, unit_indent},
        utf16::IndentContext,
    },
    utf16::Text,
};

use super::{MarkdownNodeKind, MarkdownUnitSyntax, unit_syntax::overlay_stack_contains};

#[derive(Clone)]
pub(in crate::language) enum MarkdownHtml {
    Stock,
    Configured(HtmlLanguage),
}

impl PartialEq for MarkdownHtml {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Stock, Self::Stock) => true,
            (Self::Configured(a), Self::Configured(b)) => a.same_configuration(b),
            _ => false,
        }
    }
}

impl Eq for MarkdownHtml {}

impl MarkdownHtml {
    pub(super) fn base(&self) -> &HtmlLanguage {
        static STOCK: LazyLock<HtmlLanguage> = LazyLock::new(|| {
            html_language()
                .configure(
                    Some(HtmlOptions {
                        match_closing_tags: false,
                        ..HtmlOptions::default()
                    }),
                    None,
                )
                .with_stock_mounts()
        });
        match self {
            Self::Stock => &STOCK,
            Self::Configured(base) => base,
        }
    }
}

pub(super) fn indent_html(
    syntax: &MarkdownUnitSyntax,
    context: &IndentContext<'_>,
    position: usize,
) -> Option<usize> {
    let left = syntax
        .html_overlay_at(position, Assoc::Before)
        .ok()
        .flatten();
    let overlay = left.or_else(|| overlay_on_outer_stack(syntax, position, None))?;
    unit_indent::indent_markdown_overlay(
        UnitNode::markdown_html(overlay),
        context,
        position,
        left.is_some(),
    )
}

pub(super) fn overlay_on_outer_stack(
    syntax: &MarkdownUnitSyntax,
    position: usize,
    side: Option<Assoc>,
) -> Option<&MarkdownUnitHtml> {
    let overlays = syntax.html_overlays().ok()?;
    let overlay = overlays.get(overlays.partition_point(|html| {
        html.host.end < position || html.host.end == position && side != Some(Assoc::Before)
    }))?;
    overlay_stack_contains(
        overlay.host_range(),
        overlay.included_ranges(),
        position,
        side,
    )
    .then_some(overlay)
}

/// One HTML overlay on an outer Markdown block, tag, or block comment.
/// Source positions count UTF-16 units, with one LF per stored break.
#[derive(Debug)]
pub struct MarkdownUnitHtml {
    kind: MarkdownNodeKind,
    host: Range<usize>,
    pub(in crate::language) html: SparseHtml,
}

impl MarkdownUnitHtml {
    pub(super) fn collect(
        syntax: &MarkdownUnitSyntax,
        text: &Text,
        base: &HtmlLanguage,
    ) -> Result<Vec<Self>, ParseError> {
        use MarkdownNodeKind::{CommentBlock, HTMLBlock, HTMLTag};

        let mut pending = vec![syntax.root()];
        let mut overlays = Vec::new();
        let mut source = None;
        while let Some(node) = pending.pop() {
            let kind = node.kind();
            if !matches!(kind, HTMLBlock | HTMLTag | CommentBlock) {
                pending.extend(node.children().rev());
                continue;
            }
            let host = node.range();
            let mut from = host.start;
            let mut ranges = Vec::new();
            // Like parseCode's leftOverSpace, exclude the host's immediate
            // children (quote marks). Do not join the remaining source pieces.
            for child in node.children() {
                let child = child.range();
                if from < child.start {
                    ranges.push(from..child.start);
                }
                from = child.end;
            }
            if from < host.end {
                ranges.push(from..host.end);
            }
            if ranges.is_empty() {
                continue;
            }
            let units = source.get_or_insert_with(|| text.to_units());
            if let Some(html) = base.parse_sparse(text, units, ranges)? {
                overlays.push(Self { kind, host, html });
            }
        }
        Ok(overlays)
    }

    /// The kind of the outer Markdown node.
    pub fn host_kind(&self) -> MarkdownNodeKind {
        self.kind
    }

    /// The full range of the outer Markdown node, including its children.
    pub fn host_range(&self) -> Range<usize> {
        self.host.clone()
    }

    /// The selected ranges in document coordinates. Gaps belong to Markdown.
    pub fn included_ranges(&self) -> &[Range<usize>] {
        &self.html.ranges
    }

    /// The HTML tree. Its origin is the first included range. Node ranges
    /// retain the gaps. This tree excludes nested mounts.
    pub fn tree(&self) -> &SyntaxTree {
        &self.html.tree
    }

    /// The HTML root and its descendants in document coordinates.
    pub fn root_in_source(&self) -> SyntaxNode<'_> {
        self.html.root()
    }

    /// The nested mounts on the included ranges of this HTML overlay.
    pub fn mounts(&self) -> &[HtmlUnitMount] {
        &self.html.mounts
    }

    pub(in crate::language) fn mount_at(&self, at: usize, side: Assoc) -> Option<&HtmlUnitMount> {
        self.html.mount_at(at, side)
    }

    pub(super) fn contains(&self, position: usize, side: Option<Assoc>) -> bool {
        self.html.contains(position, side)
    }
}
