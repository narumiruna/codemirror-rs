use std::ops::Range;

use codemirror_state::{Text, line_projection::splits_crlf};

use super::{
    BracketDirection,
    BracketDirection::{Backward, Forward},
    BracketMatch, editor_pair_position, supplementary_pair,
};

/// Probe logical positions around the caret in the order used by CodeMirror.
/// A marked hit, mismatch, or unmatched result stops the search. Only `None`
/// (including a distance cutoff) permits another probe.
pub fn directional_bracket_near(
    source: &str,
    head: usize,
    after_cursor: bool,
    probe: impl FnMut(usize, BracketDirection) -> Option<BracketMatch>,
) -> Option<BracketMatch> {
    directional_near(
        source,
        head,
        after_cursor,
        |at| splits_crlf(source, at),
        probe,
    )
}

/// Probe around a caret without treating content CR and LF as a raw ending.
pub fn directional_bracket_near_text(
    text: &Text,
    head: usize,
    after_cursor: bool,
    probe: impl FnMut(usize, BracketDirection) -> Option<BracketMatch>,
) -> Option<BracketMatch> {
    directional_near(
        text.as_str(),
        head,
        after_cursor,
        |at| text.splits_raw_crlf(at),
        probe,
    )
}

fn directional_near(
    source: &str,
    head: usize,
    after_cursor: bool,
    splits_ending: impl Fn(usize) -> bool,
    mut probe: impl FnMut(usize, BracketDirection) -> Option<BracketMatch>,
) -> Option<BracketMatch> {
    let before = source.get(..head)?;
    if splits_ending(head) {
        return None;
    }
    let after = &source[head..];
    let previous = || {
        Some(
            head - if head > 0 && splits_ending(head - 1) {
                2
            } else {
                before.chars().next_back()?.len_utf8()
            },
        )
    };
    let next = || {
        Some(
            head + if splits_ending(head + 1) {
                2
            } else {
                after.chars().next()?.len_utf8()
            },
        )
    };
    probe(head, Backward)
        .or_else(|| probe(previous()?, Forward))
        .or_else(|| {
            after_cursor.then(|| probe(head, Forward).or_else(|| probe(next()?, Backward)))?
        })
}

/// A node name of one UTF-16 unit can participate in a configured marked scan.
/// Native pairs of complete supplementary scalars also work.
/// `Some(None)` means its mate is missing or is a surrogate half.
pub fn named_delimiter<'a>(
    name: &str,
    direction: BracketDirection,
    pairs: &'a str,
) -> Option<Option<&'a str>> {
    let mut chars = name.chars();
    let name = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let forward = direction == Forward;
    if let Some((index, mate)) = supplementary_pair(pairs, name) {
        return (index.is_multiple_of(2) == forward).then_some(Some(mate));
    }
    let (at, index) = editor_pair_position(pairs, name)?;
    if index.is_multiple_of(2) != forward {
        return None;
    }
    let mate = if forward {
        let next = at + name.len_utf8();
        pairs[next..].chars().next().map(|ch| (next, ch))
    } else {
        pairs[..at].char_indices().next_back()
    };
    Some(mate.and_then(|(at, ch)| (ch.len_utf16() == 1).then(|| &pairs[at..at + ch.len_utf8()])))
}

/// Names of the delimiters that can match a marked start.
#[derive(Clone, Copy, Debug)]
pub enum BracketMates<'a> {
    Configured(&'a [String]),
    Text(Option<&'a str>),
    Unit(Option<u16>),
}

impl BracketMates<'_> {
    /// Check if this delimiter name is a valid mate.
    pub fn contains(&self, name: &str) -> bool {
        match self {
            Self::Configured(names) => names.iter().any(|mate| mate == name),
            Self::Text(expected) => *expected == Some(name),
            Self::Unit(expected) => {
                let mut units = name.encode_utf16();
                expected.is_some() && units.next() == *expected && units.next().is_none()
            }
        }
    }
}

impl<'a> From<Option<&'a str>> for BracketMates<'a> {
    fn from(expected: Option<&'a str>) -> Self {
        Self::Text(expected)
    }
}

/// Match siblings by visible grammar name before checking their depth role.
/// The mate need not have a delimiter property of its own.
pub fn match_named_siblings<'a, N: Copy>(
    start: Range<usize>,
    direction: BracketDirection,
    expected: impl Into<BracketMates<'a>>,
    siblings: impl DoubleEndedIterator<Item = N>,
    describe: impl Fn(N) -> (Range<usize>, &'static str),
    is_delimiter: impl Fn(N, BracketDirection) -> bool,
) -> BracketMatch {
    let found = named_sibling(
        &start,
        direction,
        expected.into(),
        siblings,
        &describe,
        is_delimiter,
    );
    let end = found
        .map(|(node, _)| describe(node).0)
        .filter(|range| !range.is_empty());
    BracketMatch {
        start,
        end,
        matched: found.is_some_and(|(_, matched)| matched),
    }
}

/// Find a marked node using the delimiter's full range, not its paint handle.
/// Return the first mate or terminal mismatch.
pub fn named_sibling<N: Copy>(
    start: &Range<usize>,
    direction: BracketDirection,
    expected: BracketMates<'_>,
    mut siblings: impl DoubleEndedIterator<Item = N>,
    describe: impl Fn(N) -> (Range<usize>, &'static str),
    is_delimiter: impl Fn(N, BracketDirection) -> bool,
) -> Option<(N, bool)> {
    let forward = direction == Forward;
    let opposite = if forward { Backward } else { Forward };
    let mut depth = 0;
    while let Some(sibling) = if forward {
        siblings.next()
    } else {
        siblings.next_back()
    } {
        let (range, name) = describe(sibling);
        if (forward && (range.start < start.end || range.end <= start.end))
            || (!forward && (range.end > start.start || range.start >= start.start))
        {
            continue;
        }
        if depth == 0 && expected.contains(name) && !range.is_empty() {
            return Some((sibling, true));
        }
        if is_delimiter(sibling, direction) {
            depth += 1;
        } else if is_delimiter(sibling, opposite) {
            if depth == 0 {
                return Some((sibling, false));
            }
            depth -= 1;
        }
    }
    None
}
