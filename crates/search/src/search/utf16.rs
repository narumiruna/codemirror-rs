//! Search cursors and headless literal search commands for lossless UTF-16 text.
//!
//! Literal search defaults to raw case-sensitive matching. Opt in to NFKD and
//! optional lowercasing with [`SearchCursor::new_normalized`] or
//! [`replace_all_normalized`]. In both modes, each stored break compares as LF
//! and content CR stays CR. Replacements take a [`Text`], so their stored
//! breaks and raw content remain distinct.
//!
//! Use [`find_next`] and [`replace_next`] to plan commands for a unit editor
//! state. Both use normalized matching. The host owns query input, edit
//! permissions, and dispatch. Find Previous, regex commands, whole-word
//! checks, custom transforms, match tests, panels, and announcements are not
//! supported here. For bounded Unicode regex search, see [`RegExpCursor`].

mod commands;
mod normalized;
mod regexp;

pub use commands::{SearchCommandPlan, find_next, replace_next};
pub use regexp::{RegExpCursor, RegExpError, RegExpMatch};

use std::{
    borrow::Cow,
    iter::{FusedIterator, Peekable},
    ops::Range,
};

use codemirror_state::{
    EditError,
    utf16::{Change, ChangeSet, Text, Units},
};

use super::literal::{advance, fallback_table};
use normalized::{NormalizedScan, normalize_query};

/// A match in the original document's UTF-16 code units.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchMatch {
    pub range: Range<usize>,
    /// False if a match starts after a changed prefix of a source code point,
    /// or ends before all its matching units have been consumed. For example,
    /// a raw match ending on a paired high surrogate includes the low
    /// surrogate and is imprecise. A start at a low surrogate can be precise.
    pub precise: bool,
}

/// An iterator over non-overlapping literal matches. It scans a shared text
/// snapshot without copying or transcoding the document window. An empty query
/// yields no matches.
pub struct SearchCursor<'q> {
    units: Peekable<Units>,
    pos: usize,
    query: Cow<'q, [u16]>,
    fallback: Vec<usize>,
    normalized: Option<NormalizedScan>,
}

impl<'q> SearchCursor<'q> {
    /// Search the entire document using raw, case-sensitive matching.
    pub fn new(text: &Text, query: &'q [u16]) -> Self {
        Self::in_range(text, query, 0..text.len()).expect("valid full document range")
    }

    /// Search only the given unit range using raw, case-sensitive matching.
    /// Search a surrogate cut by either boundary as a single unit.
    ///
    /// # Errors
    ///
    /// Return [`EditError::InvalidRange`] for a reversed or out-of-bounds range.
    pub fn in_range(text: &Text, query: &'q [u16], range: Range<usize>) -> Result<Self, EditError> {
        let pos = range.start;
        Ok(Self {
            units: text.iter_units(range)?.peekable(),
            pos,
            query: Cow::Borrowed(query),
            fallback: fallback_table(query),
            normalized: None,
        })
    }
}

impl SearchCursor<'static> {
    /// Search the entire document as in [`Self::in_range_normalized`].
    pub fn new_normalized(text: &Text, query: &[u16], ignore_case: bool) -> Self {
        Self::in_range_normalized(text, query, 0..text.len(), ignore_case)
            .expect("valid full document range")
    }

    /// Apply NFKD to the whole query and to each source code point separately,
    /// as in Search 6.7.3. With `ignore_case`, lowercase each normalized string
    /// (not full Unicode case folding). Preserve lone surrogates, including
    /// halves cut by the window. Return ranges in the original code units.
    ///
    /// # Errors
    ///
    /// Return [`EditError::InvalidRange`] for a reversed or out-of-bounds range.
    pub fn in_range_normalized(
        text: &Text,
        query: &[u16],
        range: Range<usize>,
        ignore_case: bool,
    ) -> Result<Self, EditError> {
        let pos = range.start;
        let units = text.iter_units(range)?.peekable();
        let query = normalize_query(query, ignore_case);
        let fallback = fallback_table(&query);
        Ok(Self {
            units,
            pos,
            query: Cow::Owned(query),
            fallback,
            normalized: Some(NormalizedScan::new(ignore_case)),
        })
    }
}

impl Iterator for SearchCursor<'_> {
    type Item = SearchMatch;

    fn next(&mut self) -> Option<Self::Item> {
        if self.query.is_empty() {
            return None;
        }
        if let Some(normalized) = &mut self.normalized {
            return normalized.next_match(
                &mut self.units,
                &mut self.pos,
                &self.query,
                &self.fallback,
            );
        }
        let mut matched = 0;
        while let Some(unit) = self.units.next() {
            self.pos += 1;
            matched = advance(&self.query, &self.fallback, matched, unit);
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
    replace_precise(text, SearchCursor::new(text, query), replacement)
}

/// Plan replacements for precise matches from [`SearchCursor::new_normalized`].
/// Skip imprecise hits, and keep the plan bound to the original text length.
///
/// # Errors
///
/// Return [`EditError::LengthOverflow`] if the resulting text is too long.
pub fn replace_all_normalized(
    text: &Text,
    query: &[u16],
    replacement: &Text,
    ignore_case: bool,
) -> Result<ChangeSet, EditError> {
    replace_precise(
        text,
        SearchCursor::new_normalized(text, query, ignore_case),
        replacement,
    )
}

fn replace_precise(
    text: &Text,
    hits: SearchCursor<'_>,
    replacement: &Text,
) -> Result<ChangeSet, EditError> {
    ChangeSet::of(
        text.len(),
        hits.filter(|hit| hit.precise)
            .map(|hit| Change::new(hit.range, replacement.clone())),
    )
}
