//! Finite-window literal queries with positional word rules and match tests.

use std::{borrow::Cow, iter::FusedIterator, ops::Range};

use codemirror_state::{
    Assoc, CharCategory, EditError,
    utf16::{CharCategorizer, EditorState, Text, find_cluster_break},
};

use super::{SearchCursor, SearchMatch};

const LF: &[u16] = &[b'\n' as u16];
const BACKSLASH: u16 = b'\\' as u16;

pub(super) fn unquote(input: &[u16], literal: bool) -> Cow<'_, [u16]> {
    if literal || !input.contains(&BACKSLASH) {
        return Cow::Borrowed(input);
    }
    let mut output = Vec::with_capacity(input.len());
    let mut input = input.iter().copied().peekable();
    while let Some(unit) = input.next() {
        if unit == BACKSLASH {
            let escape = match input.peek().and_then(|&unit| u8::try_from(unit).ok()) {
                Some(b'n') => b'\n',
                Some(b'r') => b'\r',
                Some(b't') => b'\t',
                Some(b'\\') => b'\\',
                _ => {
                    output.push(unit);
                    continue;
                }
            };
            input.next();
            output.push(u16::from(escape));
        } else {
            output.push(unit);
        }
    }
    Cow::Owned(output)
}

/// A predicate on the actual matched units, starting state, and unit range.
/// The units cover the original document span, even for an imprecise match.
/// Each stored line break appears as LF, regardless of the state's separator.
pub type MatchTest<'a> = dyn Fn(&[u16], &EditorState, Range<usize>) -> bool + Sync + 'a;

pub type LiteralMatchTest<'a> = MatchTest<'a>;

/// Filters applied by a normalized literal query. Both filters are optional.
#[derive(Clone, Copy, Default)]
pub struct LiteralQueryOptions<'a> {
    pub ignore_case: bool,
    /// Use the word rule at the initial main selection head for all matches.
    pub whole_word: bool,
    /// Test a candidate after the whole-word check. Rejected candidates
    /// do not hide a later overlapping match.
    pub test: Option<&'a LiteralMatchTest<'a>>,
}

/// A normalized literal cursor with pinned Search 6.7.3 candidate filtering.
/// It does not expand search-string escapes. Use LF for stored line breaks.
pub struct StateSearchCursor<'a> {
    inner: SearchCursor<'a>,
    filter: CandidateFilter<'a>,
}

impl<'a> StateSearchCursor<'a> {
    /// Scan the given range. Permit a range endpoint inside a surrogate pair.
    /// Return an error for an invalid range. An empty query yields no matches.
    pub fn new(
        state: &'a EditorState,
        query: &[u16],
        range: Range<usize>,
        options: LiteralQueryOptions<'a>,
    ) -> Result<Self, EditError> {
        let inner = SearchCursor::in_range_normalized(
            state.text(),
            query,
            range.clone(),
            options.ignore_case,
        )?;
        Ok(Self::with_cursor(state, range, options, inner))
    }

    /// Use a custom transform as in [`SearchCursor::in_range_with_normalizer`].
    /// Apply optional lowercasing after `normalize`. Apply whole-word rules
    /// and the match test to the original unit ranges, not the mapped text.
    /// A rejected candidate does not hide a later overlapping match.
    ///
    /// # Errors
    ///
    /// Return [`EditError::InvalidRange`] before calling `normalize` if the
    /// range is reversed or out of bounds.
    pub fn new_with_normalizer(
        state: &'a EditorState,
        query: &[u16],
        range: Range<usize>,
        options: LiteralQueryOptions<'a>,
        normalize: impl FnMut(&[u16]) -> Vec<u16> + Send + Sync + 'a,
    ) -> Result<Self, EditError> {
        let inner = SearchCursor::in_range_with_normalizer(
            state.text(),
            query,
            range.clone(),
            options.ignore_case,
            normalize,
        )?;
        Ok(Self::with_cursor(state, range, options, inner))
    }

    fn with_cursor(
        state: &'a EditorState,
        range: Range<usize>,
        options: LiteralQueryOptions<'a>,
        inner: SearchCursor<'a>,
    ) -> Self {
        Self {
            inner,
            filter: CandidateFilter::new(state, range, options),
        }
    }
}

impl Iterator for StateSearchCursor<'_> {
    type Item = SearchMatch;

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next_normalized(|hit| self.filter.matches(hit))
    }
}

impl FusedIterator for StateSearchCursor<'_> {}

pub(super) struct CandidateFilter<'a> {
    state: &'a EditorState,
    word: Option<WordTest>,
    test: Option<&'a LiteralMatchTest<'a>>,
}

impl<'a> CandidateFilter<'a> {
    pub(super) fn new(
        state: &'a EditorState,
        window: Range<usize>,
        options: LiteralQueryOptions<'a>,
    ) -> Self {
        let word = options.whole_word.then(|| WordTest {
            categorizer: state.char_categorizer(state.selection().main().head()),
            window,
            cached: 0..0,
            buffer: Vec::new(),
        });
        Self {
            state,
            word,
            test: options.test,
        }
    }

    pub(super) fn matches(&mut self, hit: &SearchMatch) -> bool {
        self.word
            .as_mut()
            .is_none_or(|word| word.matches(self.state.text(), &hit.range))
            && self.test.is_none_or(|test| {
                let units = self
                    .state
                    .text()
                    .slice_units(hit.range.clone(), LF)
                    .expect("valid match range");
                test(&units, self.state, hit.range.clone())
            })
    }
}

struct WordTest {
    categorizer: CharCategorizer,
    window: Range<usize>,
    cached: Range<usize>,
    buffer: Vec<u16>,
}

impl WordTest {
    fn matches(&mut self, text: &Text, hit: &Range<usize>) -> bool {
        // SearchCursor's test receives the current line's clipped buffer.
        // Only use it if both endpoints are strictly inside it. Otherwise
        // upstream takes two units of context from the full document.
        if self.cached.start < hit.start && hit.end < self.cached.end {
            return self.accept(&self.buffer, self.cached.start, hit);
        }
        let line = text.line_at(hit.end).expect("valid match endpoint");
        let start = line.range.start.max(self.window.start);
        let end = line.range.end.min(self.window.end);
        if start < hit.start && hit.end < end {
            self.cached = start..end;
            self.buffer = text
                .slice_units(self.cached.clone(), LF)
                .expect("valid line clip");
            self.accept(&self.buffer, start, hit)
        } else {
            let start = hit.start.saturating_sub(2);
            let end = hit.end.saturating_add(2).min(text.len());
            let context = text
                .slice_units(start..end, LF)
                .expect("valid match context");
            self.accept(&context, start, hit)
        }
    }

    fn accept(&self, units: &[u16], offset: usize, hit: &Range<usize>) -> bool {
        word_boundaries(
            &self.categorizer,
            units,
            hit.start - offset..hit.end - offset,
        )
    }
}

pub(super) fn word_boundaries(
    categorizer: &CharCategorizer,
    units: &[u16],
    at: Range<usize>,
) -> bool {
    [at.start, at.end].into_iter().all(|at| {
        let start =
            find_cluster_break(units, at, Assoc::Before, true).expect("valid cluster offset");
        let end = find_cluster_break(units, at, Assoc::After, true).expect("valid cluster offset");
        categorizer.category(&units[start..at]) != CharCategory::Word
            || categorizer.category(&units[at..end]) != CharCategory::Word
    })
}
