//! In-document search based on `@codemirror/search` 6.7.3.
//!
//! The editor search API uses UTF-8 byte offsets into the original [`Text`].
//! For lossless code-unit literal search and replace plans, see [`utf16`].
//! Use [`extension`] for query state, [`SearchAction`] to run search actions, and
//! [`scroll_to_match`] to change the effect used to reveal a match. Use the
//! highlight functions to create native marks in a viewport.
//!
//! Use [`search_panel_factory`] to attach a custom lifecycle to the registered
//! search panel. The host supplies panel and dialog content, focus, input,
//! scrolling, and announcements. Regexes use a subset of ECMAScript. Literal
//! cursors use NFKD normalization and support a custom transform with
//! [`SearchCursor::in_range_with_normalizer`]. Word tests use the pinned
//! cluster boundaries and can use configured language word characters.

// MIT License
//
// Copyright (C) 2018-2021 by Marijn Haverbeke <marijn@haverbeke.berlin> and others
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

mod actions;
mod commands;
mod config;
mod filter;
mod goto_line;
mod highlight;
mod literal;
mod panel;
mod query_state;
mod regexp;
mod request;
mod selection;
pub mod utf16;

use std::{fmt, iter::FusedIterator, ops::Range, sync::Arc};

use crate::{
    Change, ChangeSet, EditError, EditorState, LINE_SEPARATOR, Text,
    line_projection::{NormalizedInput, uses_default_editor_lines},
};

pub use actions::{SearchAction, SearchActionResult, search_keymap};
pub use codemirror_state::word_characters;
pub use commands::{
    find_next, find_previous, match_announcement, replace_all, replace_next,
    replacement_announcement, replacements_announcement,
};
pub use config::SearchConfig;
pub use goto_line::{
    GotoLineDialog, OpenGotoLine, goto_line, goto_line_transaction, open_goto_line,
};
pub use highlight::highlight_search_matches;
pub use literal::SearchCursor;
pub use panel::{
    SearchPanel, get_search_panel, mounted_search_panel_placement, search_panel_factory,
    search_panel_view_factory,
};
pub use query_state::{
    SearchPanelInput, close_search_panel, extension, extension_with_config, get_search_query,
    open_search_panel, search_panel_id, search_panel_open, search_panel_placement,
    set_search_query,
};
pub use regexp::RegExpCursor;
pub use request::{SearchTarget, SearchView, scroll_to_match};
pub use selection::{
    HighlightSelectionOptions, SCROLL_TO_OCCURRENCE, SelectionMatchConfig,
    highlight_selection_matches, select_matches, select_next_occurrence, select_selection_matches,
    selection_match_decorations, selection_match_extension, selection_match_options,
};
pub use utf16::{RegExpExec, RegExpGroups};

use filter::{MatchFilter, MatchTest};
use literal::LiteralPattern;
use regexp::RegExpPattern;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SearchError {
    InvalidRange,
    EmptyQuery,
    InvalidRegExp(String),
    RegExpExecution(String),
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRange => f.write_str("search range is not a valid UTF-8 byte range"),
            Self::EmptyQuery => f.write_str("search query is empty"),
            Self::RegExpExecution(reason) => f.write_str(reason),
            Self::InvalidRegExp(reason) => write!(f, "invalid or unsupported regex: {reason}"),
        }
    }
}

impl std::error::Error for SearchError {}

/// Options for either cursor. Direct cursors are case-sensitive by default.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CursorOptions {
    pub ignore_case: bool,
    pub whole_word: bool,
}

/// A match in the original text, with captures numbered from zero.
/// The text and captures retain the original line endings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchMatch<'a> {
    pub range: Range<usize>,
    /// False when the search matched only part of a normalized scalar.
    pub precise: bool,
    pub text: &'a str,
    /// Regex captures include the full match at index zero. A literal match
    /// has no captures. An optional group that did not match has value `None`.
    pub captures: Vec<Option<&'a str>>,
}

/// Query settings. By default, use case-insensitive text search and interpret
/// `\n`, `\r`, `\t`, and `\\` in literal queries and replacement text.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regexp: bool,
    /// Do not interpret escapes in literal queries or replacement text.
    /// This does not change regex syntax or capture substitution.
    pub literal: bool,
}

/// A reusable search query. Use [`Self::from_input`] to retain invalid input.
#[derive(Clone, Debug)]
pub struct SearchQuery {
    search: Arc<str>,
    replacement: Arc<str>,
    pattern: Result<Pattern, SearchError>,
    options: SearchOptions,
    test: Option<MatchTest>,
}

/// Equality follows the pinned CodeMirror query comparison. It ignores
/// the literal escape flag and compares test callbacks by identity.
impl PartialEq for SearchQuery {
    fn eq(&self, other: &Self) -> bool {
        self.search == other.search
            && self.replacement == other.replacement
            && self.options.case_sensitive == other.options.case_sensitive
            && self.options.whole_word == other.options.whole_word
            && self.options.regexp == other.options.regexp
            && self.test == other.test
    }
}

impl Eq for SearchQuery {}

#[derive(Clone, Debug)]
enum Pattern {
    Literal(LiteralPattern),
    RegExp(RegExpPattern),
}

#[derive(Clone, Copy)]
enum SearchLines {
    Raw,
    Explicit,
    ExplicitLf,
    Default,
    Stored,
}

impl SearchLines {
    fn for_scan(text: &Text, range: &Range<usize>, state: Option<&EditorState>) -> Self {
        if text.splits_raw_crlf(range.start) || text.splits_raw_crlf(range.end) {
            return Self::Raw;
        }
        if text.has_explicit_lines() {
            return Self::Stored;
        }
        let Some(state) = state else { return Self::Raw };
        let context = state.context();
        if uses_default_editor_lines(&context).expect("valid line projection") {
            Self::Default
        } else {
            match context
                .facet(&LINE_SEPARATOR)
                .expect("valid line separator facet")
                .as_deref()
            {
                Some("\n") => Self::ExplicitLf,
                Some(value) if !value.is_empty() => Self::Explicit,
                _ => Self::Raw,
            }
        }
    }

    fn breaks_lone_cr(self) -> bool {
        matches!(self, Self::Default)
    }

    fn normalizes_crlf(self) -> bool {
        !matches!(self, Self::Raw)
    }

    fn projects_pair(self, text: &Text, cr: usize) -> bool {
        match self {
            Self::Raw => false,
            Self::ExplicitLf => raw_explicit_lf_pair(text.as_str(), cr),
            Self::Explicit | Self::Default => true,
            Self::Stored => text.splits_raw_crlf(cr + 1),
        }
    }

    fn project(self, text: &Text, range: Range<usize>) -> NormalizedInput<'_> {
        let start = range.start;
        NormalizedInput::with_crlf_filter(&text.as_str()[range], self.breaks_lone_cr(), |cr| {
            self.projects_pair(text, start + cr)
        })
    }
}

// Preserve the historical CR-CRLF interpretation for raw text configured
// with explicit LF. Parsed text does not need this byte heuristic.
fn raw_explicit_lf_pair(source: &str, cr: usize) -> bool {
    cr.checked_sub(1).and_then(|at| source.as_bytes().get(at)) == Some(&b'\r')
}

impl Pattern {
    fn capture_projection<'a>(
        &self,
        text: &'a Text,
        range: &Range<usize>,
        state: Option<&EditorState>,
    ) -> Option<(&'a Text, SearchLines)> {
        if !matches!(self, Self::RegExp(pattern) if pattern.is_multiline()) {
            return None;
        }
        let lines = SearchLines::for_scan(text, range, state);
        lines.normalizes_crlf().then_some((text, lines))
    }
}

/// Search an editor snapshot using its selection, extensions, and text.
/// In parsed text, literal queries and multiline regexes see one LF per
/// stored line break. They retain CR and LF within line content. Linewise
/// regexes use the stored line bounds and omit each line terminator.
/// Raw text uses the configured editor line projection, if any. The query
/// string is not converted. Matches and captures use original bytes.
/// Text-only cursors use stored lines when present. Raw documents without a
/// state and scans with an endpoint inside a raw CRLF keep native handling.
pub struct StateSearch<'a> {
    query: &'a SearchQuery,
    state: &'a EditorState,
}

impl<'a> StateSearch<'a> {
    pub fn cursor(&self, range: Range<usize>) -> Result<SearchMatches<'a>, SearchError> {
        self.query
            .cursor_with(self.state.text(), range, Some(self.state))
    }

    pub fn find_next(
        &self,
        selection: Range<usize>,
    ) -> Result<Option<SearchMatch<'a>>, SearchError> {
        self.query
            .find_next_with(self.state.text(), selection, Some(self.state))
    }

    pub fn find_previous(
        &self,
        selection: Range<usize>,
    ) -> Result<Option<SearchMatch<'a>>, SearchError> {
        self.query
            .find_previous_with(self.state.text(), selection, Some(self.state))
    }

    pub fn replace_all(&self, template: &str) -> Result<ChangeSet, EditError> {
        self.replacements(template).map(|(changes, _)| changes)
    }

    /// Build replacements and count precise matches before combining adjacent edits.
    /// Projected multiline matches expand captures with logical LF breaks.
    /// Parse each expanded insertion with the editor state's line separator.
    pub fn replacements(&self, template: &str) -> Result<(ChangeSet, usize), EditError> {
        self.query
            .replace_all_with(self.state.text(), template, Some(self.state))
    }
}

/// The non-overlapping matches for a query in a document range.
pub enum SearchMatches<'a> {
    Literal(SearchCursor<'a>),
    RegExp(RegExpCursor<'a>),
}

impl<'a> Iterator for SearchMatches<'a> {
    type Item = SearchMatch<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Literal(cursor) => cursor.next(),
            Self::RegExp(cursor) => cursor.next(),
        }
    }
}

impl FusedIterator for SearchMatches<'_> {}

impl<'a> SearchMatches<'a> {
    /// Return a match or the execution error that terminated the scan.
    pub fn try_next(&mut self) -> Result<Option<SearchMatch<'a>>, SearchError> {
        match self {
            Self::Literal(cursor) => Ok(cursor.next()),
            Self::RegExp(cursor) => cursor
                .try_next()
                .map_err(|err| SearchError::RegExpExecution(err.to_string())),
        }
    }
}

impl SearchQuery {
    pub fn new(query: &str, options: SearchOptions) -> Result<Self, SearchError> {
        let query = Self::from_input(query, options);
        query.pattern()?;
        Ok(query)
    }

    /// Keep the input even if it is empty or the native regex engine rejects it.
    pub fn from_input(query: &str, options: SearchOptions) -> Self {
        let pattern = if options.regexp {
            RegExpPattern::new(query, !options.case_sensitive).map(Pattern::RegExp)
        } else {
            let unquoted = unquote(query, options.literal);
            Ok(Pattern::Literal(LiteralPattern::new(
                &unquoted,
                !options.case_sensitive,
            )))
        };
        Self {
            search: query.into(),
            replacement: "".into(),
            pattern,
            options,
            test: None,
        }
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    pub fn options(&self) -> SearchOptions {
        self.options
    }

    pub fn is_valid(&self) -> bool {
        !self.search.is_empty() && self.pattern.is_ok()
    }

    /// Store the replacement input with this query. Text-level replacement
    /// helpers take an explicit template; pass [`Self::replacement_text`] to use it.
    pub fn with_replacement(mut self, replacement: impl Into<Arc<str>>) -> Self {
        self.replacement = replacement.into();
        self
    }

    pub fn replacement_text(&self) -> &str {
        &self.replacement
    }

    /// Test each match after applying whole-word rules, before returning or replacing it.
    /// A text-only search supplies a state with that text and default configuration.
    pub fn with_test(
        mut self,
        test: impl Fn(&SearchMatch<'_>, &EditorState) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.test = Some(MatchTest::new(test));
        self
    }

    /// Use the editor's current state to resolve language word characters and match tests.
    pub fn in_state<'a>(&'a self, state: &'a EditorState) -> StateSearch<'a> {
        StateSearch { query: self, state }
    }

    /// Open the query cursor independently of command validity. An empty
    /// literal has no hits; an empty regex can return zero-width hits.
    pub fn cursor<'a>(
        &self,
        text: &'a Text,
        range: Range<usize>,
    ) -> Result<SearchMatches<'a>, SearchError> {
        self.cursor_with(text, range, None)
    }

    fn cursor_with<'a>(
        &self,
        text: &'a Text,
        range: Range<usize>,
        state: Option<&EditorState>,
    ) -> Result<SearchMatches<'a>, SearchError> {
        check_range(text, &range)?;
        Ok(self.cursor_in(
            text,
            range,
            self.pattern.as_ref().map_err(Clone::clone)?,
            state,
        ))
    }

    /// Find the first match after the selection, then wrap to the start.
    /// Literal search omits a scalar split by the wrap limit in UTF-16 units.
    /// It does not return the same match as the selection.
    pub fn find_next<'a>(
        &self,
        text: &'a Text,
        selection: Range<usize>,
    ) -> Result<Option<SearchMatch<'a>>, SearchError> {
        self.find_next_with(text, selection, None)
    }

    fn find_next_with<'a>(
        &self,
        text: &'a Text,
        selection: Range<usize>,
        state: Option<&EditorState>,
    ) -> Result<Option<SearchMatch<'a>>, SearchError> {
        check_range(text, &selection)?;
        let pattern = self.pattern()?;
        let mut found = self
            .cursor_in(text, selection.end..text.len(), pattern, state)
            .try_next()?;
        if found.is_none() {
            let end = match pattern {
                Pattern::Literal(pattern) => {
                    let lines = SearchLines::for_scan(text, &selection, state);
                    selection.start
                        + literal_window_bytes(
                            text,
                            selection.start..text.len(),
                            pattern.units,
                            lines,
                            false,
                        )
                }
                Pattern::RegExp(_) => selection.start,
            };
            found = self.cursor_in(text, 0..end, pattern, state).try_next()?;
        }
        Ok(self.exclude_selection(found, selection))
    }

    /// Find the last match before the selection, then wrap to the end.
    /// Literal search omits scalars split by the wrap limit or a reverse
    /// chunk boundary in UTF-16 units. It does not return the same match as
    /// the selection. Linewise regex search starts after a scalar split by a
    /// reverse chunk boundary but can still inspect preceding text on the line.
    /// Multiline patterns see the low surrogate
    /// at the start of the window, but scan from the next scalar boundary.
    /// Matches with endpoints or captures that split a scalar are skipped.
    pub fn find_previous<'a>(
        &self,
        text: &'a Text,
        selection: Range<usize>,
    ) -> Result<Option<SearchMatch<'a>>, SearchError> {
        self.find_previous_with(text, selection, None)
    }

    fn find_previous_with<'a>(
        &self,
        text: &'a Text,
        selection: Range<usize>,
        state: Option<&EditorState>,
    ) -> Result<Option<SearchMatch<'a>>, SearchError> {
        check_range(text, &selection)?;
        let pattern = self.pattern()?;
        let mut found = self.last(text, 0..selection.start, pattern, state)?;
        if found.is_none() {
            let start = match pattern {
                Pattern::Literal(pattern) => {
                    let lines = SearchLines::for_scan(text, &selection, state);
                    selection.end
                        - literal_window_bytes(text, 0..selection.end, pattern.units, lines, true)
                }
                Pattern::RegExp(_) => selection.end,
            };
            found = self.last(text, start..text.len(), pattern, state)?;
        }
        Ok(self.exclude_selection(found, selection))
    }

    /// Expand the replacement template for a match of this query.
    /// Regex templates support `$$`, `$&`, and decimal capture numbers.
    /// The longest valid capture prefix wins. An unmatched group expands to
    /// `undefined`, as in CodeMirror 6.7.3. Other dollar forms remain literal.
    pub fn replacement(&self, result: &SearchMatch<'_>, template: &str) -> String {
        self.expand_template(result, &unquote(template, self.options.literal), None)
    }

    fn replacement_in_state(
        &self,
        state: &EditorState,
        from: usize,
        result: &SearchMatch<'_>,
    ) -> String {
        let text = state.text();
        // Both the initial scan and its wrapped fallback have a bound at `from`.
        let projection =
            self.pattern.as_ref().ok().and_then(|pattern| {
                pattern.capture_projection(text, &(from..text.len()), Some(state))
            });
        self.expand_template(
            result,
            &unquote(self.replacement_text(), self.options.literal),
            projection,
        )
    }

    /// Build non-overlapping replacements against the original text.
    /// Leave partial matches of normalized scalars unchanged. An invalid query
    /// or a regex execution error makes no changes. The caller enforces edit permissions.
    pub fn replace_all(&self, text: &Text, template: &str) -> Result<ChangeSet, EditError> {
        self.replace_all_with(text, template, None)
            .map(|(changes, _)| changes)
    }

    fn replace_all_with(
        &self,
        text: &Text,
        template: &str,
        state: Option<&EditorState>,
    ) -> Result<(ChangeSet, usize), EditError> {
        let Ok(pattern) = self.pattern() else {
            return Ok((ChangeSet::default(), 0));
        };
        let template = unquote(template, self.options.literal);
        let range = 0..text.len();
        let projection = pattern.capture_projection(text, &range, state);
        let mut cursor = self.cursor_in(text, range, pattern, state);
        let mut replacements = Vec::new();
        loop {
            match cursor.try_next() {
                Ok(Some(hit)) if hit.precise => {
                    let replacement = self.expand_template(&hit, &template, projection);
                    replacements.push((hit.range, replacement));
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                // The edit-only API treats a failed query as a no-op. Never
                // commit earlier replacements from an incomplete scan.
                Err(_) => return Ok((ChangeSet::default(), 0)),
            }
        }
        let count = replacements.len();
        let changes = match state {
            Some(state) => state.changes(replacements),
            None => ChangeSet::new(
                replacements
                    .into_iter()
                    .map(|(range, insert)| Change::new(range, insert))
                    .collect(),
            ),
        }?;
        Ok((changes, count))
    }

    fn expand_template(
        &self,
        result: &SearchMatch<'_>,
        template: &str,
        projection: Option<(&Text, SearchLines)>,
    ) -> String {
        if self.options.regexp {
            expand_replacement(template, result, projection)
        } else {
            template.to_owned()
        }
    }

    fn pattern(&self) -> Result<&Pattern, SearchError> {
        if self.search.is_empty() {
            return Err(SearchError::EmptyQuery);
        }
        self.pattern.as_ref().map_err(Clone::clone)
    }

    fn cursor_in<'a>(
        &self,
        text: &'a Text,
        range: Range<usize>,
        pattern: &Pattern,
        state: Option<&EditorState>,
    ) -> SearchMatches<'a> {
        self.cursor_in_window(text, range, pattern, state, [false; 2])
    }

    fn cursor_in_window<'a>(
        &self,
        text: &'a Text,
        range: Range<usize>,
        pattern: &Pattern,
        state: Option<&EditorState>,
        split: [bool; 2],
    ) -> SearchMatches<'a> {
        let filter =
            MatchFilter::for_query(self.options.whole_word, self.test.as_ref(), text, state);
        let lines = SearchLines::for_scan(text, &range, state);
        match pattern {
            Pattern::Literal(pattern) => SearchMatches::Literal(SearchCursor::with_filter(
                text,
                range,
                pattern.clone(),
                filter,
                lines,
            )),
            Pattern::RegExp(regexp) => SearchMatches::RegExp(RegExpCursor::with_pattern(
                text,
                range,
                regexp.clone(),
                filter,
                lines,
                split,
                state
                    .filter(|_| matches!(lines, SearchLines::Default))
                    .and_then(crate::line_projection::command_line_projection),
            )),
        }
    }

    fn last<'a>(
        &self,
        text: &'a Text,
        range: Range<usize>,
        pattern: &Pattern,
        state: Option<&EditorState>,
    ) -> Result<Option<SearchMatch<'a>>, SearchError> {
        const CHUNK: usize = 10_000;
        let lines = SearchLines::for_scan(text, &range, state);
        // Carry the extra unit from a split surrogate pair to avoid shifting
        // the next window's cut.
        let retreat = |(from, extra), units: usize| {
            let (bytes, extra) = take_units(text, range.start..from, units - extra, lines, true);
            (from - bytes, extra)
        };
        match pattern {
            Pattern::Literal(literal) => {
                let mut end = (range.end, 0);
                loop {
                    let (start, extra) = retreat(end, CHUNK.saturating_add(literal.units));
                    // A window that starts inside a surrogate pair cannot
                    // match the whole scalar. At the end, retreat already
                    // rounds a split pair out of the window.
                    let start = if extra == 0 { start } else { start + 4 };
                    let SearchMatches::Literal(mut cursor) =
                        self.cursor_in(text, start..end.0, pattern, state)
                    else {
                        unreachable!("literal query cursor");
                    };
                    let found = std::iter::from_fn(|| cursor.next_overlapping()).last();
                    if found.is_some() || start == range.start {
                        return Ok(found);
                    }
                    end = retreat(end, CHUNK);
                }
            }
            Pattern::RegExp(regexp) => {
                let mut cut = (range.end, 0);
                loop {
                    cut = retreat(cut, CHUNK);
                    let (start, extra) = cut;
                    // The linewise cursor skips a low surrogate at its start.
                    // Keep the original cut for both the guard and the next window.
                    let skip_split = extra != 0 && !regexp.is_multiline();
                    let scan_start = if skip_split { start + 4 } else { start };
                    let mut cursor = self.cursor_in_window(
                        text,
                        scan_start..range.end,
                        pattern,
                        state,
                        [extra != 0 && !skip_split, false],
                    );
                    let clipped = extra != 0;
                    let mut found = None;
                    while let Some(hit) = cursor.try_next()? {
                        found = Some(hit);
                    }
                    // Rescan a wider window if a match may be clipped at its start.
                    if (start == range.start && !clipped)
                        || found.as_ref().is_some_and(|matched| {
                            let prefix = start..matched.range.start;
                            let (bytes, overhang) =
                                take_units(text, prefix.clone(), 10 + extra, lines, false);
                            bytes < prefix.len() || overhang != 0
                        })
                    {
                        return Ok(found);
                    }
                }
            }
        }
    }

    fn exclude_selection<'a>(
        &self,
        result: Option<SearchMatch<'a>>,
        selection: Range<usize>,
    ) -> Option<SearchMatch<'a>> {
        result.filter(|found| self.options.regexp || found.range != selection)
    }
}

fn check_range(text: &Text, range: &Range<usize>) -> Result<(), SearchError> {
    text.slice(range.clone())
        .map(|_| ())
        .ok_or(SearchError::InvalidRange)
}

fn literal_window_bytes(
    text: &Text,
    range: Range<usize>,
    units: usize,
    lines: SearchLines,
    reverse: bool,
) -> usize {
    let (bytes, extra) = take_units(text, range, units, lines, reverse);
    // A UTF-16 search window can contain only half of a surrogate pair. Do not
    // include the full four-byte scalar when the literal cursor cannot see it.
    if extra == 0 { bytes } else { bytes - 4 }
}

// Window lengths use UTF-16 units. Include the entire scalar when a cut
// would split it in the native buffer. Use absolute offsets for CRLF policy.
fn take_units(
    text: &Text,
    range: Range<usize>,
    mut units: usize,
    lines: SearchLines,
    reverse: bool,
) -> (usize, usize) {
    let start = range.start;
    let mut chars = text.as_str()[range].char_indices();
    let mut bytes = 0;
    while units > 0 {
        let next = if reverse {
            chars.next_back()
        } else {
            chars.next()
        };
        let Some((at, ch)) = next else { break };
        bytes += ch.len_utf8();
        if reverse {
            if ch == '\n'
                && chars.as_str().ends_with('\r')
                && lines.projects_pair(text, start + at - 1)
            {
                chars.next_back();
                bytes += 1;
            }
        } else if ch == '\r'
            && chars.as_str().starts_with('\n')
            && lines.projects_pair(text, start + at)
        {
            chars.next();
            bytes += 1;
        }
        let size = ch.len_utf16();
        if size > units {
            return (bytes, size - units);
        }
        units -= size;
    }
    (bytes, 0)
}

fn unquote(text: &str, literal: bool) -> std::borrow::Cow<'_, str> {
    if literal || !text.contains('\\') {
        return text.into();
    }
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let unquoted = match chars.peek() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some('\\') => '\\',
                _ => {
                    result.push(ch);
                    continue;
                }
            };
            chars.next();
            result.push(unquoted);
        } else {
            result.push(ch);
        }
    }
    result.into()
}

fn expand_replacement(
    template: &str,
    result: &SearchMatch<'_>,
    projection: Option<(&Text, SearchLines)>,
) -> String {
    let mut output = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(at) = rest.find('$') {
        output.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(tail) = rest.strip_prefix('$') {
            output.push('$');
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix('&') {
            append_capture(&mut output, result.text, projection);
            rest = tail;
        } else if let Some((length, capture)) = capture_prefix(rest, result.captures.len()) {
            append_capture(
                &mut output,
                result.captures[capture].unwrap_or("undefined"),
                projection,
            );
            rest = &rest[length..];
        } else {
            output.push('$');
        }
    }
    output.push_str(rest);
    output
}

fn append_capture(output: &mut String, capture: &str, projection: Option<(&Text, SearchLines)>) {
    // Recover the original position to apply the same line policy as the scan.
    if let Some((text, lines)) = projection
        && capture.contains('\r')
        && let Some(from) = capture
            .as_ptr()
            .addr()
            .checked_sub(text.as_str().as_ptr().addr())
        && let Some(to) = from.checked_add(capture.len())
        && text.as_str().get(from..to) == Some(capture)
    {
        output.push_str(&lines.project(text, from..to).text);
    } else {
        output.push_str(capture);
    }
}

fn capture_prefix(rest: &str, count: usize) -> Option<(usize, usize)> {
    let mut prefix = None;
    let mut number = 0usize;
    for (index, byte) in rest.bytes().take_while(u8::is_ascii_digit).enumerate() {
        // A larger number (or an overflow) cannot become a capture number by
        // adding more digits. Keep the longest prefix that was in range.
        number = number
            .saturating_mul(10)
            .saturating_add((byte - b'0') as usize);
        if number >= count {
            break;
        }
        if number != 0 {
            prefix = Some((index + 1, number));
        }
    }
    prefix
}
