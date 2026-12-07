//! Whole-word and custom match tests for the unit regex cursor.

use std::{iter::FusedIterator, ops::Range};

use codemirror_state::utf16::{CharCategorizer, EditorState};

use super::{
    RegExpCursor, RegExpError, RegExpMatch,
    query::{MatchTest, word_boundaries},
};

/// Match options for the lossless Unicode regex cursor and commands.
#[derive(Clone, Copy, Default)]
pub struct RegExpQueryOptions<'a> {
    pub ignore_case: bool,
    /// Use the word rule at the main selection head. Check the endpoints in
    /// the actual regex input window, not in the full document.
    pub whole_word: bool,
    /// Test a candidate after the whole-word check. A rejected match still
    /// advances the regex scan past that match.
    pub test: Option<&'a MatchTest<'a>>,
}

/// A lossless regex cursor with whole-word or custom match tests.
pub struct StateRegExpCursor<'a> {
    inner: RegExpCursor<'a>,
    filter: RegExpFilter<'a>,
}

impl<'a> StateRegExpCursor<'a> {
    /// Search a unit range. Range, syntax, and work limits are the same as
    /// for [`RegExpCursor::in_range`].
    pub fn new(
        state: &'a EditorState,
        pattern: &[u16],
        range: Range<usize>,
        options: RegExpQueryOptions<'a>,
    ) -> Result<Self, RegExpError> {
        let inner = RegExpCursor::in_range(state.text(), pattern, range, options.ignore_case)?;
        let filter = RegExpFilter::new(state, options);
        Ok(Self { inner, filter })
    }

    /// Return an accepted match, or the VM error that terminated the scan.
    pub fn try_next(&mut self) -> Result<Option<RegExpMatch>, RegExpError> {
        self.filter.next(&mut self.inner)
    }
}

impl Iterator for StateRegExpCursor<'_> {
    type Item = RegExpMatch;

    fn next(&mut self) -> Option<Self::Item> {
        self.try_next().ok().flatten()
    }
}

impl FusedIterator for StateRegExpCursor<'_> {}

pub(super) struct RegExpFilter<'a> {
    state: &'a EditorState,
    word: Option<CharCategorizer>,
    test: Option<&'a MatchTest<'a>>,
}

impl<'a> RegExpFilter<'a> {
    pub(super) fn new(state: &'a EditorState, options: RegExpQueryOptions<'a>) -> Self {
        Self {
            state,
            word: options
                .whole_word
                .then(|| state.char_categorizer(state.selection().main().head())),
            test: options.test,
        }
    }

    pub(super) fn next(
        &self,
        cursor: &mut RegExpCursor<'_>,
    ) -> Result<Option<RegExpMatch>, RegExpError> {
        cursor.next_filtered(|units, origin, at| {
            (at.is_empty()
                || self
                    .word
                    .as_ref()
                    .is_none_or(|cat| word_boundaries(cat, units, at.clone())))
                && self.test.is_none_or(|test| {
                    test(
                        &units[at.clone()],
                        self.state,
                        origin + at.start..origin + at.end,
                    )
                })
        })
    }
}
