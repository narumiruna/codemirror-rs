use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditError,
    autocomplete::brackets::utf16::CloseBracketSyntax,
    language::{
        brackets::{BracketDirection, BracketMates, named_sibling},
        lezer::{CLOSED_BY, NodeProp, OPENED_BY},
        utf16::{BracketConfig, BracketMatch, BracketSyntax, match_brackets_with},
    },
    utf16::EditorState,
};

use super::{JsonUnitNode, JsonUnitSyntax};

/// Select which part of a lossless JSON delimiter is tested and highlighted.
pub type JsonUnitBracketHandle =
    Arc<dyn for<'a> Fn(JsonUnitNode<'a>) -> Option<JsonUnitNode<'a>> + Send + Sync>;

/// The handle selector for this JSON node type. A selector can omit a handle
/// by returning `None`. Its node must be from the same syntax snapshot.
/// This property is read by [`JsonUnitSyntax`], not by a JSON tree mounted
/// in a lossless YAML front matter wrapper. Set the [LR unit handle property]
/// for that mount instead.
///
/// [LR unit handle property]: crate::language::lezer::UNIT_BRACKET_MATCHING_HANDLE
pub static UNIT_BRACKET_MATCHING_HANDLE: LazyLock<NodeProp<Option<JsonUnitBracketHandle>>> =
    LazyLock::new(NodeProp::new);

impl BracketSyntax for JsonUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        direction: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        // For bracket scans only, unresolved tail positions use the root
        // row. Quote input still needs a node inside the published tree.
        let resolve = |at, side| self.resolve(at, Some(side)).unwrap_or(0);
        let node = self.unit_node(resolve(pos, direction));
        if let Some(found) = self.named_pair(node, pos as f64, direction, config) {
            return Ok(Some(found));
        }
        match_brackets_with(state, pos, direction, config, |at| {
            std::ptr::eq(self.row(resolve(at, Assoc::After)), node.node_type())
        })
    }
}

impl crate::language::utf16::NumberBracketSyntax for JsonUnitSyntax {
    fn match_number(
        &self,
        s: &crate::utf16::numeric::StateSnapshot,
        pos: f64,
        direction: Assoc,
    ) -> Result<Option<crate::language::utf16::NumberBracketMatch>, EditError> {
        // A point outside the published tree resolves to the root, not to
        // the token touching the document boundary.
        let resolve = |p: f64, side| {
            if p >= 0. && p.fract() == 0. && p <= s.text().length() {
                self.resolve(p as usize, Some(side)).unwrap_or(0)
            } else {
                0
            }
        };
        let node = self.unit_node(resolve(pos, direction));
        if let Some(found) = self.named_pair(node, pos, direction, BracketConfig::default()) {
            return Ok(Some(found.into()));
        }
        Ok(crate::language::utf16::match_number_brackets_with(
            s,
            pos,
            direction,
            |at| std::ptr::eq(self.row(resolve(at, Assoc::After)), node.node_type()),
        ))
    }
}

impl JsonUnitSyntax {
    fn named_pair(
        &self,
        node: JsonUnitNode<'_>,
        pos: f64,
        direction: Assoc,
        config: BracketConfig<'_>,
    ) -> Option<BracketMatch> {
        let direction = match direction {
            Assoc::After => BracketDirection::Forward,
            Assoc::Before => BracketDirection::Backward,
        };
        let pairs = if config.brackets.is_empty() {
            BracketConfig::default().brackets
        } else {
            config.brackets
        };
        for token in std::iter::successors(Some(node), |node| node.parent()) {
            let range = token.range();
            let Some(expected) = mates(token, direction, pairs).filter(|_| !range.is_empty())
            else {
                continue;
            };
            let Some(start) = handle(token).filter(|range| match direction {
                BracketDirection::Forward => range.start as f64 <= pos && pos < range.end as f64,
                BracketDirection::Backward => (range.start as f64) < pos && pos <= range.end as f64,
            }) else {
                continue;
            };
            let found = named_sibling(
                &range,
                direction,
                expected,
                token.parent().into_iter().flat_map(JsonUnitNode::children),
                |sibling| (sibling.range(), sibling.node_type().name()),
                |sibling, scan| mates(sibling, scan, pairs).is_some(),
            );
            return Some(BracketMatch {
                start,
                end: found.and_then(|(node, matched)| {
                    handle(node).filter(|range| matched || !range.is_empty())
                }),
                matched: found.is_some_and(|(_, matched)| matched),
            });
        }
        None
    }
}

fn mates<'a>(
    node: JsonUnitNode<'a>,
    direction: BracketDirection,
    pairs: &[u16],
) -> Option<BracketMates<'a>> {
    let row = node.node_type();
    let forward = direction == BracketDirection::Forward;
    let key = if forward { &*CLOSED_BY } else { &*OPENED_BY };
    if let Some(names) = row.prop(key) {
        return Some(BracketMates::Configured(names));
    }
    let mut units = row.name().encode_utf16();
    let unit = units.next()?;
    if units.next().is_some() {
        return None;
    }
    let index = pairs.iter().position(|&pair| pair == unit)?;
    (index.is_multiple_of(2) == forward).then(|| BracketMates::Unit(pairs.get(index ^ 1).copied()))
}

fn handle(token: JsonUnitNode<'_>) -> Option<Range<usize>> {
    let selected = match token.node_type().prop(&UNIT_BRACKET_MATCHING_HANDLE) {
        Some(Some(select)) => select(token)?,
        _ => token,
    };
    std::ptr::eq(selected.syntax, token.syntax).then(|| selected.range())
}
