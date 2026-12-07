//! Search cursors and headless search commands for lossless UTF-16 text.
//!
//! Literal search defaults to raw case-sensitive matching. Opt in to NFKD and
//! optional lowercasing with [`SearchCursor::new_normalized`] or
//! [`replace_all_normalized`]. For a custom transform after NFKD, use
//! [`SearchCursor::in_range_with_normalizer`]. Before normalization, each
//! stored break is LF and content CR stays CR. The edit-only helpers
//! [`replace_all`] and [`replace_all_normalized`] take a [`Text`] as the
//! replacement, so its stored breaks and raw content remain distinct.
//!
//! Use [`find_next`], [`find_previous`], [`replace_next`],
//! [`replace_all_command`], [`select_matches`], and [`select_selection_matches`]
//! to plan commands with normalized literal matching. To apply whole-word rules
//! or a custom match test, pass [`LiteralQueryOptions`] to [`StateSearchCursor`]
//! or to [`find_next_with_options`], [`find_previous_with_options`],
//! [`replace_next_with_options`], [`replace_all_command_with_options`], or
//! [`select_matches_with_options`]. Use [`StateSearchCursor::new_with_normalizer`]
//! to combine custom normalization with these filters in a cursor. The
//! commands retain their built-in normalization.
//!
//! [`replace_all_regexp_command`] and [`select_regexp_matches`] use the
//! Unicode syntax of [`RegExpCursor`]. Use [`find_next_regexp`],
//! [`find_previous_regexp`], and [`replace_next_regexp`] to navigate and replace
//! regex matches. Use [`RegExpQueryOptions`] with the `_with_options`
//! commands or [`StateRegExpCursor`] for whole-word and custom match tests.
//! Replace commands honor the state's read-only flag. The host owns query
//! input, other edit permissions, transaction filtering, and dispatch.
//!
//! Literal and regex navigation and replacement add typed [`ANNOUNCE`]
//! effects. Present these messages after dispatch. A match uses its range and line
//! number in the starting state, even when a replacement moves the selection.
//! Its excerpt includes up to 30 UTF-16 units of context on each side, bounded
//! by the match's first and last lines and trimmed at nearby breaks. Render
//! stored breaks with the state's output separator; keep raw line content and
//! lone surrogates. Replace Next announces an edit before the next match, if
//! any. Replace All announces the number of precise matches replaced.
//! Configure translations with [`codemirror_state::utf16::StateConfig::with_phrases`].
//! Bulk selection does not announce. Read-only states can still select matches.
//! Find and Replace reveal the match with [`MATCH_REVEAL`]. Use
//! [`scroll_to_match`] to replace that effect with a host-defined effect.
//! Install [`extension`] to retain a [`SearchQuery`] and the requested panel
//! state. A lossless view mounts the panel through its shared registry.
//! Set the stock side with [`search_panel_placement`], or install a custom
//! constructor with [`search_panel_factory`]. Use [`get_search_panel`] to
//! read the mounted [`StockSearchPanel`]. Edit its fields with
//! [`stock_search_form_mut`]; accepted query effects synchronize them.
//! Use [`select_next_occurrence`] for selection expansion and matching,
//! [`selection_match_extension`] for configured marks, and [`goto_line`] for a
//! centered reveal from the dialog's opening snapshot. The host supplies
//! controls, focus, scrolling, and rendering.

mod announce;
mod bulk;
mod commands;
mod highlight;
mod match_scroll;
mod navigation;
mod normalized;
mod panel;
mod panel_form;
mod query;
mod query_spec;
mod query_state;
pub(super) mod regexp;
mod regexp_commands;
mod regexp_query;

pub use super::{HighlightSelectionOptions, SearchOptions, SearchPanelInput, SelectionMatchConfig};
pub use announce::ANNOUNCE;
pub use bulk::{
    replace_all_command, replace_all_command_with_options, select_matches,
    select_matches_with_options, select_selection_matches,
};
pub use commands::{
    SearchCommandPlan, find_next, find_next_with_options, find_previous,
    find_previous_with_options, replace_next, replace_next_with_options,
};
pub use highlight::{
    SearchHighlight, SelectionMatch, highlight_search_matches, highlight_selection_matches,
    selection_match_decorations, selection_match_extension, selection_match_options,
};
pub use match_scroll::{MATCH_REVEAL, MatchReveal, SearchTarget, scroll_to_match};
pub use navigation::{
    SEARCH_REVEAL, SearchReveal, goto_line, goto_line_in, select_next_occurrence,
};
pub use panel::{
    StockSearchPanel, get_search_panel, search_panel_factory, search_panel_id,
    search_panel_placement, stock_search_form_mut,
};
pub use panel_form::{SearchPanelField, SearchPanelFields, SearchPanelForm};
pub use query::{LiteralMatchTest, LiteralQueryOptions, MatchTest, StateSearchCursor};
pub use query_spec::{QueryCommand, QueryCommandResult, QueryCursor, QueryMatch, SearchQuery};
pub use query_state::{
    SearchConfig, close_search_panel, extension, get_search_query, open_search_panel,
    search_panel_open, set_search_query,
};
pub use regexp::{RegExpCursor, RegExpError, RegExpExec, RegExpGroups, RegExpMatch};
pub use regexp_commands::{
    RegExpCommandError, find_next_regexp, find_next_regexp_with_options, find_previous_regexp,
    find_previous_regexp_with_options, replace_all_regexp_command,
    replace_all_regexp_command_with_options, replace_next_regexp, replace_next_regexp_with_options,
    select_regexp_matches, select_regexp_matches_with_options,
};
pub use regexp_query::{RegExpQueryOptions, StateRegExpCursor};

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
use normalized::{NormalizedScan, ScanMode};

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

type CandidateTest<'a> = dyn FnMut(&SearchMatch) -> bool + Send + Sync + 'a;

/// An iterator over non-overlapping literal matches. It scans a shared text
/// snapshot without copying or transcoding the document window. An empty query
/// after normalization yields no matches.
pub struct SearchCursor<'q> {
    units: Peekable<Units>,
    pos: usize,
    query: Cow<'q, [u16]>,
    fallback: Vec<usize>,
    normalized: NormalizedScan<'q>,
    text: Text,
    range: Range<usize>,
    test: Option<Box<CandidateTest<'q>>>,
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
            units: text.iter_units(range.clone())?.peekable(),
            pos,
            query: Cow::Borrowed(query),
            fallback: fallback_table(query),
            normalized: NormalizedScan::raw(),
            text: text.clone(),
            range,
            test: None,
        })
    }

    /// Search a range with a transform after NFKD and before optional lowercasing.
    /// Call `normalize` once on the whole query at construction, then on each
    /// source code point as the cursor scans it. The callback receives and
    /// returns UTF-16 units, which can include lone surrogates. A clipped
    /// surrogate half is passed as a single unit. Empty output contributes no
    /// matching units, but the cursor still scans when the mapped query is empty.
    ///
    /// Matches use original unit ranges. A match can start after an unchanged
    /// prefix, even between surrogate halves. A match of only an appended
    /// suffix after an unchanged code point can have an empty, precise range.
    ///
    /// # Errors
    ///
    /// Return [`EditError::InvalidRange`] before calling `normalize` if the
    /// range is reversed or out of bounds.
    pub fn in_range_with_normalizer(
        text: &Text,
        query: &[u16],
        range: Range<usize>,
        ignore_case: bool,
        normalize: impl FnMut(&[u16]) -> Vec<u16> + Send + Sync + 'q,
    ) -> Result<Self, EditError> {
        Self::in_range_with_scan(
            text,
            query,
            range,
            NormalizedScan::with_normalizer(ignore_case, Box::new(normalize)),
        )
    }

    fn in_range_with_scan(
        text: &Text,
        query: &[u16],
        range: Range<usize>,
        mut normalized: NormalizedScan<'q>,
    ) -> Result<Self, EditError> {
        let pos = range.start;
        let units = text.iter_units(range.clone())?.peekable();
        let query = normalized.map_query(query);
        let fallback = fallback_table(&query);
        Ok(Self {
            units,
            pos,
            query: Cow::Owned(query),
            fallback,
            normalized,
            text: text.clone(),
            range,
            test: None,
        })
    }
}

impl<'q> SearchCursor<'q> {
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
        Self::in_range_with_scan(text, query, range, NormalizedScan::new(ignore_case))
    }
}

impl<'q> SearchCursor<'q> {
    /// Test candidates against the clipped text fragment containing the final source unit.
    /// The candidate can start before the fragment. A stored break is a separate LF fragment.
    pub fn with_candidate_test(
        mut self,
        mut test: impl FnMut(Range<usize>, &[u16], usize) -> bool + Send + Sync + 'q,
    ) -> Self {
        let text = self.text.clone();
        let window = self.range.clone();
        let mut cached = 0..0;
        let mut buffer = Vec::new();
        self.test = Some(Box::new(move |hit| {
            let last = hit.range.end - 1;
            if !cached.contains(&last) {
                let line = text.line_at(last).expect("valid candidate end");
                cached = if last == line.range.end {
                    last..last + 1
                } else {
                    line.range.start.max(window.start)..line.range.end.min(window.end)
                };
                buffer = text
                    .slice_units(cached.clone(), &[10])
                    .expect("valid fragment");
            }
            test(hit.range.clone(), &buffer, cached.start)
        }));
        self
    }

    /// Continue the scan without dropping prefixes shared with the preceding match.
    pub fn next_overlapping(&mut self) -> Option<SearchMatch> {
        self.scan(ScanMode::FirstOverlapping, |_| true)
    }

    fn next_normalized(&mut self, accept: impl FnMut(&SearchMatch) -> bool) -> Option<SearchMatch> {
        self.scan(ScanMode::First, accept)
    }

    fn scan(
        &mut self,
        mode: ScanMode,
        mut accept: impl FnMut(&SearchMatch) -> bool,
    ) -> Option<SearchMatch> {
        self.normalized.scan(
            &mut self.units,
            &mut self.pos,
            &self.query,
            &self.fallback,
            mode,
            |hit| self.test.as_mut().is_none_or(|test| test(hit)) && accept(hit),
        )
    }
}

impl Iterator for SearchCursor<'_> {
    type Item = SearchMatch;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_normalized(|_| true)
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
