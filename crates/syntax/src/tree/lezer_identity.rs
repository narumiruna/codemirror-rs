//! Record sharing after the ordinary synchronous Lezer unit parse has finished.

use std::ops::Range;

use codemirror_state::utf16::{ChangeDesc, Text};

use super::{SyntaxNode, SyntaxTree};
use crate::{ParseError, Parser};

const GRAMMAR: u16 = 3;
const RULE_DECLARATION: u16 = 4;
const BUFFER_UNITS: usize = 1024;
const GAP_MARGIN: usize = 25;
// This optional post-parse check must not scan or split an unbounded arena.
const MAX_UNITS: usize = 64 * 1024;
const MAX_RECORDS: usize = 8192;

struct Declaration {
    span: Range<usize>,
    records: Range<usize>,
    left: Range<usize>,
    right: Range<usize>,
}

impl Parser {
    /// Synchronous attachment path for the stock Lezer grammar. Always run
    /// the full unit parse with its normal limits. Share records for at most
    /// one plain top-level rule after an interior shifted edit, only if the
    /// fragment's exact units and every new record agree with the old result.
    /// `before` must be the previous tree's input; the change description is
    /// in the same UTF-16 coordinates. An ineligible tree stays unchanged.
    #[doc(hidden)]
    pub fn parse_lezer_unit_attachment(
        &self,
        input: &[u16],
        strict: bool,
        previous: Option<(&SyntaxTree, &Text, &ChangeDesc)>,
    ) -> Result<SyntaxTree, ParseError> {
        let mut tree = self.parse_dfa_utf16(input, strict)?;
        if let Some(current) = tree.lezer_declaration(self, input.len()) {
            if let Some((old, records, shift)) = previous.and_then(|(old, before, changes)| {
                let candidate = old.lezer_declaration(self, before.len())?;
                if !old.nodes.is_frozen_block(&candidate.records) {
                    return None;
                }
                let shift = candidate.verified_shift(&current, before, input, changes)?;
                same_records(old, &candidate, &tree, &current, shift).then_some((
                    old,
                    candidate.records,
                    shift,
                ))
            }) {
                tree.nodes
                    .replace_range(current.records, &old.nodes, records, shift);
            } else {
                tree.nodes.freeze_range(current.records);
            }
        }
        Ok(tree)
    }
}

impl SyntaxTree {
    fn lezer_declaration(&self, parser: &Parser, len: usize) -> Option<Declaration> {
        let root = self.root();
        if !(4 * BUFFER_UNITS + 1..=MAX_UNITS).contains(&len)
            || self.nodes.len() > MAX_RECORDS
            || !self.belongs_to(parser)
            || root.term() != GRAMMAR
            || root.name() != "Grammar"
            || root.range() != (0..len)
            // EOF recovery may return a root that spans the input. Do not
            // retain or consume a candidate from a tree with error records.
            || (0..self.nodes.len()).any(|id| self.nodes[id].term == 0)
        {
            return None;
        }
        let mut siblings = root.children();
        let (mut left, mut node) = (siblings.next()?, siblings.next()?);
        for right in siblings {
            if node.term() == RULE_DECLARATION
                && node.name() == "RuleDeclaration"
                && node.range().len() > BUFFER_UNITS
                && plain_closed_rule(node)
                && let Some(records) = closed_records(node)
            {
                return Some(Declaration {
                    span: node.range(),
                    records,
                    left: left.range(),
                    right: right.range(),
                });
            }
            (left, node) = (node, right);
        }
        None
    }
}

fn plain_closed_rule(node: SyntaxNode<'_>) -> bool {
    let mut children = node.children();
    if children.len() != 2 || children.next().unwrap().name() != "RuleName" {
        return false;
    }
    let body = children.next().unwrap();
    body.name() == "Body"
        && body.children().next().is_some_and(|n| n.name() == "{")
        && body
            .children()
            .next_back()
            .is_some_and(|n| n.name() == "}" && n.range().end == node.range().end)
}

fn closed_records(node: SyntaxNode<'_>) -> Option<Range<usize>> {
    // A reverse post-order walk must cover exactly one contiguous interval.
    // Reject unrelated records or any child link that leaves this block.
    let span = node.range();
    let end = node.id + 1;
    let mut next = end;
    let mut pending = vec![node];
    while let Some(child) = pending.pop() {
        let range = child.range();
        if child.id + 1 != next || range.start < span.start || range.end > span.end {
            return None;
        }
        next = child.id;
        pending.extend(child.children());
    }
    Some(next..end)
}

impl Declaration {
    fn in_gap(&self, gap: &Range<usize>) -> bool {
        // Require real neighbors in addition to the pinned open-edge margin.
        // Whitespace alone does not guard a fragment cut.
        gap.start < self.left.start
            && !self.left.is_empty()
            && self.left.end <= self.span.start
            && gap.start + GAP_MARGIN <= self.span.start
            && self.span.end + GAP_MARGIN <= gap.end
            && self.span.end <= self.right.start
            && !self.right.is_empty()
            && self.right.end < gap.end
    }

    fn verified_shift(
        &self,
        current: &Self,
        before: &Text,
        input: &[u16],
        changes: &ChangeDesc,
    ) -> Option<isize> {
        if changes.length() != before.len() || changes.new_length() != input.len() {
            return None;
        }
        let (old, new) = changes.gaps().find(|(old, new)| {
            old.start != new.start
                && old.start > 0
                && new.start > 0
                && old.end < before.len()
                && new.end < input.len()
                && self.in_gap(old)
                && current.in_gap(new)
        })?;
        let shift = new.start as isize - old.start as isize;
        (shift_range(&self.span, shift) == current.span
            && before
                .iter_units(old)
                .ok()?
                .eq(input.get(new)?.iter().copied()))
        .then_some(shift)
    }
}

fn shift_range(range: &Range<usize>, shift: isize) -> Range<usize> {
    range.start.wrapping_add_signed(shift)..range.end.wrapping_add_signed(shift)
}

fn same_records(
    old: &SyntaxTree,
    candidate: &Declaration,
    tree: &SyntaxTree,
    current: &Declaration,
    shift: isize,
) -> bool {
    // Compare all published fields, including child order and IDs relative
    // to the start of each interval. Translation preserves the new tree's
    // indices, so its existing parent links need no changes.
    candidate.records.len() == current.records.len()
        && candidate
            .records
            .clone()
            .zip(current.records.clone())
            .all(|(a, b)| {
                let a = SyntaxNode { tree: old, id: a };
                let b = SyntaxNode { tree, id: b };
                a.term() == b.term()
                    && shift_range(&a.range(), shift) == b.range()
                    && a.children().len() == b.children().len()
                    && a.children().zip(b.children()).all(|(a, b)| {
                        a.id - candidate.records.start == b.id - current.records.start
                    })
            })
}
