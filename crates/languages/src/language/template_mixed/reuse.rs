//! Reuse complete script mounts selected in one unchanged HTML input segment.
//! Nested scripts and template overlays require guards on both sides.
use super::{Child, LayerParser, attachment::Ready};
use crate::language::{
    BodyFragment, UnitMountParser, body_fragments::overlay_fragments, html::stylesheet_donor,
};
use crate::{
    language::{
        body_fragments::unchanged_gaps,
        html::{HtmlUnitMount, TemplateMountKind, mount_on},
        javascript::JavascriptTop,
        lezer::{SyntaxNode, SyntaxTree},
    },
    utf16::{ChangeDesc, Text},
};
use std::{ops::Range, sync::Arc};

const MIN_INPUT: usize = 4 * 1024; // LR enables fragments only above four buffer lengths.
const MARGIN: usize = 25;
pub(super) struct Receipt {
    element: Range<usize>,
    body: Range<usize>,
    tree: Arc<SyntaxTree>,
    left: Option<Range<usize>>,
    right: Option<Range<usize>>,
    nested: bool,
}
pub(super) fn capture(
    root: SyntaxNode<'_>,
    mounts: &[HtmlUnitMount],
    included: &[Range<usize>],
) -> Vec<Receipt> {
    if root.range().len() <= MIN_INPUT || mounts.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut parents = vec![root];
    while let Some(parent) = parents.pop() {
        let nested = parent.name() == "Element";
        let mut nodes = parent.children().peekable();
        let mut left = None;
        while let Some(node) = nodes.next() {
            if node.name() == "Element" {
                let mut children = node.children();
                if let (Some(open), Some(body), Some(close), None) = (
                    children.next(),
                    children.next(),
                    children.next(),
                    children.next(),
                ) && open.name() == "OpenTag"
                    && body.name() == "ScriptText"
                    && close.name() == "CloseTag"
                    && let Some(mount) = mount_on(mounts, body)
                    && mount.tree().root().name() == "Script"
                    && mount.tree().root().range() == (0..body.range().len())
                {
                    out.push(Receipt {
                        element: node.range(),
                        body: body.range(),
                        tree: mount.shared_tree(),
                        left: left.clone(),
                        right: nodes.peek().filter(|n| !n.is_error()).map(|n| n.range()),
                        nested,
                    });
                } else {
                    parents.push(node);
                }
            }
            left = (!node.is_error()).then(|| node.range());
        }
    }
    // Never transfer an object across an excluded part of an element or guard.
    out.retain(|r| contains(included, &r.guarded_span()));
    out.sort_unstable_by_key(|r| r.element.start);
    out
}
impl Receipt {
    fn guarded_span(&self) -> Range<usize> {
        self.left.as_ref().map_or(self.element.start, |r| r.start)
            ..self.right.as_ref().map_or(self.element.end, |r| r.end)
    }
}
fn contains(included: &[Range<usize>], span: &Range<usize>) -> bool {
    let i = included.partition_point(|r| r.end <= span.start);
    included
        .get(i)
        .is_some_and(|r| r.start <= span.start && span.end <= r.end)
}

pub(super) struct Candidates {
    previous: Arc<Ready>,
    changes: ChangeDesc,
    inverse: ChangeDesc,
    gaps: Vec<(Range<usize>, Range<usize>, bool)>,
}
impl Candidates {
    pub(super) fn new(previous: &Arc<Ready>, changes: &ChangeDesc) -> Option<Arc<Self>> {
        (changes.new_length() > MIN_INPUT
            && (!previous.receipts.is_empty()
                || previous
                    .html_mounts()
                    .iter()
                    .any(HtmlUnitMount::is_stylesheet_donor)))
        .then(|| {
            Arc::new(Self {
                previous: previous.clone(),
                changes: changes.clone(),
                inverse: changes.inverted(),
                gaps: unchanged_gaps(changes).collect(),
            })
        })
    }
    pub(super) fn stylesheet_fragments(
        &self,
        parser: &UnitMountParser,
        ranges: &[Range<usize>],
    ) -> Vec<BodyFragment<'_>> {
        let Some(start) =
            self.inverse
                .map_pos(ranges[0].start, crate::Assoc::After, crate::MapMode::Simple)
        else {
            return Vec::new();
        };
        let Some((tree, prior)) = stylesheet_donor(self.previous.html_mounts(), parser, start)
        else {
            return Vec::new();
        };
        overlay_fragments(tree, prior, ranges, &self.changes)
    }
    pub(super) fn select(
        &self,
        child: &Child,
        cutoff: usize,
        overlay: bool,
        included: &[Range<usize>],
    ) -> Option<Reused> {
        let span = child.element.as_ref()?;
        if span.end > cutoff
            || !matches!(
                child.parser,
                LayerParser::Javascript(_, JavascriptTop::Script)
            )
            || child.ranges.as_slice() != std::slice::from_ref(&child.anchor)
        {
            return None;
        }
        let i = self
            .gaps
            .partition_point(|(_, new, _)| new.end <= span.start);
        let (old, new, last) = self.gaps.get(i)?;
        if new.start > span.start || span.end > new.end {
            return None;
        }
        let start = old.start + (span.start - new.start);
        let i = self
            .previous
            .receipts
            .binary_search_by_key(&start, |r| r.element.start)
            .ok()?;
        let r = &self.previous.receipts[i];
        if r.element.len() != span.len()
            || r.body.len() != child.anchor.len()
            || r.body.start - start != child.anchor.start - span.start
        {
            return None;
        }
        // A complete intervening sibling bounds Lezer's open-fragment cut.
        // Without such a witness do not guess a boundary from distance alone.
        let open_start = old.start != 0 || new.start != 0;
        if (open_start && start - old.start < MARGIN) || (!last && old.end - r.element.end < MARGIN)
        {
            return None;
        }
        if (r.nested || overlay || open_start)
            && !r.left.as_ref().is_some_and(|guard| {
                old.start < guard.start && guard.start < guard.end && guard.end <= start
            })
        {
            return None;
        }
        if (r.nested || overlay || !last)
            && !r.right.as_ref().is_some_and(|guard| {
                r.element.end <= guard.start && guard.start < guard.end && guard.end < old.end
            })
        {
            return None;
        }
        let guarded = r.guarded_span();
        if !contains(
            included,
            &(span.start.checked_sub(start - guarded.start)?
                ..span.end.checked_add(guarded.end - r.element.end)?),
        ) {
            return None;
        }
        Some(Reused {
            tree: r.tree.clone(),
            range: child.anchor.clone(),
            kind: child.html_kind?,
        })
    }
}
pub(super) struct Reused {
    tree: Arc<SyntaxTree>,
    range: Range<usize>,
    kind: TemplateMountKind,
}
impl Reused {
    pub(super) fn mount(self, text: &Text) -> HtmlUnitMount {
        HtmlUnitMount::reused_template_body(self.tree, self.range, self.kind, text)
    }
}
