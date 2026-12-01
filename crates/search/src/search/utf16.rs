//! Literal search and Replace All plans for lossless UTF-16 state text.
//!
//! Compare raw code units, case-sensitively. Each stored line break compares
//! as one LF, just like a content LF. A content CR stays CR; CRLF is not folded
//! into LF. Replacements take a [`Text`] so their stored breaks and raw content
//! remain distinct.
//!
//! This API does not perform NFKD normalization, case folding, escape or
//! template expansion, whole-word checks, custom transforms or match tests,
//! or regex search. It does not run editor commands or dispatch changes.

use std::{iter::FusedIterator, ops::Range};

use codemirror_state::{
    EditError,
    utf16::{Change, ChangeSet, Text, code_point_at, code_point_size},
};

use super::literal::{advance, fallback_table};

/// A match in the original document's UTF-16 code units.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchMatch {
    pub range: Range<usize>,
    /// False if the query ends on a high surrogate paired within the window.
    /// In that case the range includes the following low surrogate. A match
    /// can start precisely at a low surrogate, even within a pair.
    pub precise: bool,
}

/// An iterator over non-overlapping literal matches. It copies the units in
/// the scan window, then scans them without converting to UTF-8.
/// An empty query yields no matches.
pub struct SearchCursor<'q> {
    units: Vec<u16>,
    base: usize,
    pos: usize,
    query: &'q [u16],
    fallback: Vec<usize>,
}

impl<'q> SearchCursor<'q> {
    /// Search the entire document.
    pub fn new(text: &Text, query: &'q [u16]) -> Self {
        Self::in_range(text, query, 0..text.len()).expect("valid full document range")
    }

    /// Search only the given unit range. A surrogate cut by either range
    /// boundary is searched as a single unit, without looking outside it.
    ///
    /// # Errors
    ///
    /// Return [`EditError::InvalidRange`] for a reversed or out-of-bounds range.
    pub fn in_range(text: &Text, query: &'q [u16], range: Range<usize>) -> Result<Self, EditError> {
        let base = range.start;
        let window = text.slice(range)?;
        Ok(Self {
            units: if query.is_empty() {
                Vec::new()
            } else {
                window.to_units()
            },
            base,
            pos: 0,
            query,
            fallback: fallback_table(query),
        })
    }
}

impl Iterator for SearchCursor<'_> {
    type Item = SearchMatch;

    fn next(&mut self) -> Option<Self::Item> {
        let mut matched = 0;
        while let Some(&unit) = self.units.get(self.pos) {
            self.pos += 1;
            matched = advance(self.query, &self.fallback, matched, unit);
            if matched == self.query.len() {
                let start = self.pos - matched;
                // With no transform, each start is exact, even at a low half.
                // At the end, the reference cursor consumes the whole code point.
                let ends_inside_pair = code_point_at(&self.units, self.pos - 1)
                    .is_some_and(|point| code_point_size(point) == 2);
                self.pos += usize::from(ends_inside_pair);
                return Some(SearchMatch {
                    range: self.base + start..self.base + self.pos,
                    precise: !ends_inside_pair,
                });
            }
        }
        None
    }
}

impl FusedIterator for SearchCursor<'_> {}

/// Plan replacements for all precise, non-overlapping matches in the original
/// document. Skip imprecise hits. The returned set is bound to the original
/// length even if there are no edits. The caller applies it and checks edit
/// permissions.
///
/// # Errors
///
/// Return [`EditError::LengthOverflow`] if the resulting text is too long.
pub fn replace_all(text: &Text, query: &[u16], replacement: &Text) -> Result<ChangeSet, EditError> {
    ChangeSet::of(
        text.len(),
        SearchCursor::new(text, query)
            .filter(|hit| hit.precise)
            .map(|hit| Change::new(hit.range, replacement.clone())),
    )
}
