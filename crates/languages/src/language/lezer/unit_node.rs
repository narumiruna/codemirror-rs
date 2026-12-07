//! Borrow a lossless syntax tree with its direct mounts and overlays.

use std::{iter, ops::Range};

use crate::{
    Assoc,
    language::{
        angular::{AngularUnitRegion, AngularUnitSyntax},
        html::{HtmlUnitMount, HtmlUnitSyntax, SparseHtml, mount_on},
        markdown::MarkdownUnitHtml,
        php::PhpUnitSyntax,
        template_units::TemplateUnitSyntax,
        vue::{VueUnitSyntax, VueUnitTemplate},
        yaml::frontmatter_language::utf16::YamlUnitFrontmatter,
    },
};

use super::{NodeType, StyledNode, SyntaxNode, SyntaxTree};

#[derive(Clone, Copy)]
enum Host<'a> {
    Angular(&'a AngularUnitSyntax),
    AngularRegion(&'a AngularUnitRegion),
    Frontmatter(&'a YamlUnitFrontmatter),
    Html(&'a HtmlUnitSyntax),
    MarkdownHtml(&'a MarkdownUnitHtml),
    Disjoint(&'a SparseHtml),
    SparseHtml(&'a SparseHtml),
    Vue(&'a VueUnitSyntax),
    VueTemplate(&'a VueUnitTemplate),
}

#[derive(Clone, Copy)]
pub(in crate::language) struct UnitNode<'a> {
    node: SyntaxNode<'a>,
    offset: usize,
    host: Option<Host<'a>>,
}

impl<'a> UnitNode<'a> {
    pub(in crate::language) fn unmounted(node: SyntaxNode<'a>) -> Self {
        Self {
            node,
            offset: 0,
            host: None,
        }
    }

    pub(in crate::language) fn syntax(self) -> SyntaxNode<'a> {
        self.node
    }

    pub(in crate::language) fn syntax_in_source(self) -> SyntaxNode<'a> {
        self.node
            .shifted(self.offset)
            .expect("unit node fits its source")
    }

    pub(super) fn is_disjoint_overlay_host(self) -> bool {
        matches!(self.host, Some(Host::Disjoint(..)))
    }

    pub(in crate::language) fn absolute(self) -> SyntaxNode<'a> {
        self.node
            .shifted(self.offset)
            .expect("node within mounted text")
    }

    pub(in crate::language) fn frontmatter(wrapper: &'a YamlUnitFrontmatter) -> Self {
        Self {
            host: Some(Host::Frontmatter(wrapper)),
            ..Self::unmounted(wrapper.wrapper.root())
        }
    }

    pub(in crate::language) fn html(html: &'a HtmlUnitSyntax) -> Self {
        Self {
            host: Some(Host::Html(html)),
            ..Self::unmounted(html.tree().root())
        }
    }

    pub(in crate::language) fn markdown_html(html: &'a MarkdownUnitHtml) -> Self {
        Self {
            host: Some(Host::MarkdownHtml(html)),
            ..Self::unmounted(html.root_in_source())
        }
    }

    pub(in crate::language) fn sparse_html(html: &'a SparseHtml) -> Self {
        Self {
            host: Some(Host::SparseHtml(html)),
            ..Self::unmounted(html.root())
        }
    }

    pub(in crate::language) fn php(php: &'a PhpUnitSyntax) -> Self {
        Self {
            host: php.base_overlay().map(|html| Host::Disjoint(&html.syntax)),
            ..Self::unmounted(php.tree().root())
        }
    }

    pub(in crate::language) fn template(template: &'a TemplateUnitSyntax) -> Self {
        Self {
            host: template
                .base_overlay()
                .map(|html| Host::Disjoint(&html.syntax)),
            ..Self::unmounted(template.tree().root())
        }
    }

    pub(in crate::language) fn vue(vue: &'a VueUnitSyntax) -> Self {
        Self {
            host: Some(Host::Vue(vue)),
            ..Self::unmounted(vue.host().tree().root())
        }
    }

    pub(in crate::language) fn vue_template(template: &'a VueUnitTemplate) -> Self {
        Self {
            host: Some(Host::VueTemplate(template)),
            ..Self::mounted(template.tree(), template.range().start)
        }
    }

    pub(in crate::language) fn angular(angular: &'a AngularUnitSyntax) -> Self {
        Self {
            host: Some(Host::Angular(angular)),
            ..Self::unmounted(angular.host().tree().root())
        }
    }

    pub(in crate::language) fn angular_region(region: &'a AngularUnitRegion) -> Self {
        Self {
            host: Some(Host::AngularRegion(region)),
            ..Self::mounted(region.tree(), region.range().start)
        }
    }

    pub(super) fn sparse_html_mounts(self) -> &'a [HtmlUnitMount] {
        match self.host {
            Some(Host::MarkdownHtml(html)) => html.mounts(),
            Some(Host::SparseHtml(html)) => &html.mounts,
            _ => &[],
        }
    }

    fn html_host(self) -> Option<&'a HtmlUnitSyntax> {
        match self.host {
            Some(Host::Angular(angular)) => Some(angular.host()),
            Some(Host::Html(html)) => Some(html),
            Some(Host::Vue(vue)) => Some(vue.host()),
            _ => None,
        }
    }

    fn html_mount_at(self, at: usize, side: Assoc) -> Option<&'a HtmlUnitMount> {
        match self.host {
            Some(Host::MarkdownHtml(html)) => html.mount_at(at, side),
            Some(Host::SparseHtml(html)) => html.mount_at(at, side),
            _ => self.html_host()?.mount_at(at, side),
        }
    }

    fn html_mount_on(self, node: SyntaxNode<'_>) -> Option<&'a HtmlUnitMount> {
        match self.host {
            Some(Host::MarkdownHtml(html)) => mount_on(html.mounts(), node),
            Some(Host::SparseHtml(html)) => mount_on(&html.mounts, node),
            _ => self.html_host()?.mount_on(node),
        }
    }

    fn mounted(tree: &'a SyntaxTree, offset: usize) -> Self {
        Self {
            offset,
            ..Self::unmounted(tree.root())
        }
    }

    pub(in crate::language) fn children(self) -> impl DoubleEndedIterator<Item = Self> + 'a {
        self.node.children().map(move |child| {
            match self.host {
                Some(Host::Angular(angular)) => {
                    if let Some(region) = angular.region_on(child) {
                        return Self::angular_region(region);
                    }
                }
                Some(Host::AngularRegion(region)) => {
                    if let Some(script) = region.script_on(child) {
                        return Self::mounted(script.tree(), script.range().start);
                    }
                }
                Some(Host::Frontmatter(wrapper)) => {
                    if let Some(mount) = wrapper.mount_on(child) {
                        return Self::mounted(&mount.tree, mount.range.start);
                    }
                }
                Some(Host::Vue(vue)) => {
                    if let Some(template) = vue.template_on(child) {
                        return Self::vue_template(template);
                    }
                }
                Some(Host::VueTemplate(template)) => {
                    if let Some(expression) = template.expression_on(child) {
                        return Self::mounted(expression.tree(), expression.range().start);
                    }
                }
                Some(Host::Disjoint(..)) => return Self::unmounted(child),
                _ => (),
            }
            if let Some(mount) = self
                .html_mount_on(child)
                .filter(|mount| !mount.is_overlay())
            {
                return Self::mounted(mount.tree(), mount.range().start);
            }
            Self {
                node: child,
                ..self
            }
        })
    }

    fn contiguous_overlay(self) -> Option<Self> {
        let mount = self
            .html_mount_on(self.node)
            .filter(|mount| mount.is_overlay())?;
        Some(Self::mounted(mount.tree(), mount.range().start))
    }

    fn overlay(self) -> Option<Self> {
        match self.host {
            Some(Host::Disjoint(html)) => Some(Self::sparse_html(html)),
            _ => self.contiguous_overlay(),
        }
    }

    pub(super) fn overlay_at(self, pos: usize, side: Option<Assoc>) -> Option<Self> {
        self.overlay().filter(|root| match self.host {
            Some(Host::Disjoint(html)) => html.contains(pos, side),
            _ => root.contains(pos, side),
        })
    }

    pub(in crate::language) fn enter(self, pos: usize, side: Option<Assoc>) -> Option<Self> {
        self.overlay_at(pos, side)
            .or_else(|| self.enter_child(pos, side))
    }

    pub(in crate::language) fn enter_child(self, pos: usize, side: Option<Assoc>) -> Option<Self> {
        self.children().find(|child| child.contains(pos, side))
    }

    pub(in crate::language) fn resolve_children(mut self, pos: usize, side: Option<Assoc>) -> Self {
        while let Some(child) = self.enter_child(pos, side) {
            self = child;
        }
        self
    }

    /// Whether resolve can start in this node without ascending to its parent.
    pub(in crate::language) fn holds_for_numeric_resolve(self, pos: usize, side: f64) -> bool {
        let span = self.range();
        let starts_before = if side < 1.0 {
            span.start < pos
        } else {
            span.start <= pos
        };
        let ends_after = if side > -1.0 {
            pos < span.end
        } else {
            pos <= span.end
        };
        !span.is_empty() && starts_before && ends_after
    }

    /// Resolve from this root with Lezer's numeric selector, ignoring overlays.
    pub(in crate::language) fn resolve_numeric_root(mut self, pos: usize, side: f64) -> Self {
        if !self.holds_for_numeric_resolve(pos, side) {
            return self;
        }
        loop {
            let matches = |child: &Self| numeric_child_matches(child.range(), pos, side);
            // Lezer enters an ordinary tree from the first child. Inside a
            // TreeBuffer, its nonpositive selectors use the last match.
            let child = if self.node.is_packed() && side <= 0.0 {
                self.children().rfind(matches)
            } else {
                self.children().find(matches)
            };
            let Some(child) = child else { break };
            self = child;
        }
        self
    }

    /// The stack of nodes at a position, innermost first. An overlay adds
    /// another path without removing the host path.
    pub(in crate::language) fn stack_at(self, pos: usize, side: Option<Assoc>) -> Vec<Self> {
        let mut host: Vec<_> =
            iter::successors(Some(self), |node| node.enter_child(pos, side)).collect();
        let disjoint = match self.host {
            Some(Host::Disjoint(html)) => Some(html.ranges.as_slice()),
            _ => None,
        };
        let overlay = host
            .iter()
            .rev()
            .find_map(|node| node.overlay())
            .filter(|root| {
                if disjoint.is_some() {
                    // resolveStack also considers the branch through a gap.
                    let range = root.range();
                    range.start <= pos && pos <= range.end
                } else {
                    root.contains(pos, side)
                }
            });
        let Some(overlay) = overlay else {
            host.reverse();
            return host;
        };
        let mut inner: Vec<_> =
            iter::successors(Some(overlay), |node| node.enter(pos, side)).collect();
        let mut stack = Vec::with_capacity(host.len() + inner.len());
        let host_first = disjoint.is_some_and(|ranges| !disjoint_contains(ranges, pos, side));
        while let (Some(host_node), Some(inner_node)) = (host.last(), inner.last()) {
            let (outer, inner_range) = (host_node.range(), inner_node.range());
            let choose_host = if host_first {
                !(inner_range.start > outer.start || inner_range.end < outer.end)
            } else {
                outer.start > inner_range.start || outer.end < inner_range.end
            };
            stack.push(if choose_host { host.pop() } else { inner.pop() }.unwrap());
        }
        stack.extend(host.into_iter().rev());
        stack.extend(inner.into_iter().rev());
        stack
    }

    pub(in crate::language) fn parent_stack(
        self,
        pos: usize,
        side: Assoc,
        caret: bool,
    ) -> Vec<Self> {
        let mut stack = self.stack_at(pos, Some(side));
        if matches!(self.host, Some(Host::Vue(_)))
            && let Some((holder, overlay)) = stack.iter().find_map(|node| {
                let overlay = node.overlay()?;
                Some((node.range().start, overlay))
            })
            && !overlay.contains(pos, Some(side))
        {
            let range = overlay.range();
            // resolveStack checks overlay bounds relative to the holder against
            // the document position when it starts on the outer path.
            if (range.start - holder..=range.end - holder).contains(&pos) {
                let index = stack.partition_point(|node| {
                    let outer = node.range();
                    range.start <= outer.start && outer.end <= range.end
                });
                stack.insert(index, overlay);
            }
        }
        // The caret command resolves right before left. At the end of a
        // quoted overlay the right lookup stays in the host value, so the
        // left lookup starts there too. This does not affect range selections.
        if caret
            && side == Assoc::Before
            && self
                .html_mount_at(pos, Assoc::After)
                .is_some_and(|mount| mount.is_overlay() && mount.range().end == pos)
        {
            stack.retain(|node| node.host.is_some());
        }
        stack
    }

    pub(in crate::language) fn contains(self, pos: usize, side: Option<Assoc>) -> bool {
        let range = self.range();
        let after = side == Some(Assoc::After);
        let before = side == Some(Assoc::Before);
        !range.is_empty()
            && (range.start < pos || after && range.start == pos)
            && (pos < range.end || before && pos == range.end)
    }

    pub(in crate::language) fn range(self) -> Range<usize> {
        self.project(self.node.range())
    }

    pub(in crate::language) fn project(self, range: Range<usize>) -> Range<usize> {
        range.start + self.offset..range.end + self.offset
    }
}

/// Test the side of a position against sorted nonempty overlay ranges.
pub(in crate::language) fn disjoint_contains(
    ranges: &[Range<usize>],
    position: usize,
    side: Option<Assoc>,
) -> bool {
    let before = side == Some(Assoc::Before);
    let index =
        ranges.partition_point(|range| range.end < position || (range.end == position && !before));
    ranges.get(index).is_some_and(|range| {
        range.start < position || (range.start == position && side == Some(Assoc::After))
    })
}

/// Lezer's child selector is an exact case match, not a sign comparison.
pub(in crate::language) fn numeric_child_matches(
    span: Range<usize>,
    pos: usize,
    side: f64,
) -> bool {
    match side {
        -2.0 => span.start < pos,
        -1.0 => span.start < pos && pos <= span.end,
        0.0 => span.start < pos && pos < span.end,
        1.0 => span.start <= pos && pos < span.end,
        2.0 => pos < span.end,
        4.0 => true,
        _ => false,
    }
}

impl<'a> StyledNode<'a> for UnitNode<'a> {
    fn child(self, index: usize) -> Option<Self> {
        self.children().nth(index)
    }

    fn overlay(self) -> Option<Self> {
        self.contiguous_overlay()
    }

    fn overlay_range(self, overlay: Self) -> Range<usize> {
        self.html_mount_on(self.node)
            .map_or_else(|| overlay.range(), HtmlUnitMount::range)
    }

    fn range(self) -> Range<usize> {
        self.range()
    }

    fn name(self) -> &'a str {
        self.node.name()
    }

    fn node_type(self) -> Option<&'a NodeType> {
        self.node.node_type()
    }
}
