//! Search and literal Replace All plans for lossless UTF-16 state text.
//!
//! Literal search compares raw code units, case-sensitively. Each stored
//! line break compares as one LF, just like a content LF. A content CR stays
//! CR; CRLF does not become LF. Replacements take a [`Text`] so their stored
//! breaks and raw content remain distinct.
//!
//! Literal search and replacement do not use normalization, case folding,
//! escape or template expansion, whole-word checks, custom transforms, or
//! match tests. This module does not run editor commands or dispatch changes.
//! For bounded Unicode regex search, see [`RegExpCursor`].

mod regexp;

pub use regexp::{RegExpCursor, RegExpError, RegExpMatch};

use std::{
    iter::{FusedIterator, Peekable},
    ops::Range,
};

use codemirror_state::{
    EditError,
    utf16::{Change, ChangeSet, Text, Units},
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

/// An iterator over non-overlapping literal matches. It scans a shared text
/// snapshot without copying the window or converting to UTF-8.
/// An empty query yields no matches.
pub struct SearchCursor<'q> {
    units: Peekable<Units>,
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
        let pos = range.start;
        Ok(Self {
            units: text.iter_units(range)?.peekable(),
            pos,
            query,
            fallback: fallback_table(query),
        })
    }
}

impl Iterator for SearchCursor<'_> {
    type Item = SearchMatch;

    fn next(&mut self) -> Option<Self::Item> {
        if self.query.is_empty() {
            return None;
        }
        let mut matched = 0;
        while let Some(unit) = self.units.next() {
            self.pos += 1;
            matched = advance(self.query, &self.fallback, matched, unit);
            if matched == self.query.len() {
                let start = self.pos - matched;
                // Starts are exact even at a low half. The reference consumes
                // the whole code point at the end. A pair can span storage
                // leaves, but not a stored break (which the iterator emits as LF).
                let ends_inside_pair = matches!(unit, 0xd800..=0xdbff)
                    && self
                        .units
                        .next_if(|&next| matches!(next, 0xdc00..=0xdfff))
                        .is_some();
                self.pos += usize::from(ends_inside_pair);
                return Some(SearchMatch {
                    range: start..self.pos,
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
