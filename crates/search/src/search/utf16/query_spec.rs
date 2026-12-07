//! Reusable search input and command routing for unit-coordinate states.

use std::{fmt, iter::FusedIterator, ops::Range, sync::Arc};

use codemirror_state::utf16::{EditorState, TransactionPlan};

use super::{
    LiteralQueryOptions, MatchTest, RegExpCommandError, RegExpQueryOptions, SearchCommandPlan,
    SearchOptions, SearchPanelInput, SearchTarget, StateRegExpCursor, StateSearchCursor,
    find_next_regexp_with_options, find_next_with_options, find_previous_regexp_with_options,
    find_previous_with_options, open_search_panel, query::unquote, query_state::stored_query,
    regexp, replace_all_command_with_options, replace_all_regexp_command_with_options,
    replace_next_regexp_with_options, replace_next_with_options, select_matches_with_options,
    select_regexp_matches_with_options,
};

type Callback = dyn Fn(&[u16], &EditorState, Range<usize>) -> bool + Send + Sync;

/// Original unit strings, query options, and an optional candidate test.
/// Validity is limited to the syntax supported by [`super::RegExpCursor`], not
/// ECMAScript in general. A query retains the input even when it cannot run.
#[derive(Clone)]
pub struct SearchQuery {
    search: Arc<[u16]>,
    unquoted: Arc<[u16]>,
    replace: Arc<[u16]>,
    options: SearchOptions,
    valid: bool,
    test: Option<Arc<Callback>>,
}

impl SearchQuery {
    pub fn from_input(search: &[u16], options: SearchOptions) -> Self {
        let search: Arc<[u16]> = search.into();
        let unquoted = if options.regexp {
            search.clone()
        } else {
            match unquote(&search, options.literal) {
                std::borrow::Cow::Borrowed(_) => search.clone(),
                std::borrow::Cow::Owned(unquoted) => unquoted.into(),
            }
        };
        let valid = !search.is_empty()
            && (!options.regexp || regexp::is_supported(&search, !options.case_sensitive));
        Self {
            search,
            unquoted,
            replace: Arc::new([]),
            options,
            valid,
            test: None,
        }
    }

    pub fn search(&self) -> &[u16] {
        &self.search
    }

    pub fn replacement_text(&self) -> &[u16] {
        &self.replace
    }

    pub fn options(&self) -> SearchOptions {
        self.options
    }

    pub fn is_valid(&self) -> bool {
        self.valid
    }

    pub(super) fn literal_len(&self) -> usize {
        self.unquoted.len()
    }

    pub fn with_replacement(mut self, replace: &[u16]) -> Self {
        self.replace = replace.into();
        self
    }

    /// Test accepted candidates after whole-word filtering. The test sees
    /// original coordinates and LF for any stored breaks.
    pub fn with_test(
        mut self,
        test: impl Fn(&[u16], &EditorState, Range<usize>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.test = Some(Arc::new(test));
        self
    }

    pub fn test(&self) -> Option<&MatchTest<'_>> {
        self.test.as_deref().map(|test| test as &MatchTest<'_>)
    }

    fn literal_options(&self) -> LiteralQueryOptions<'_> {
        LiteralQueryOptions {
            ignore_case: !self.options.case_sensitive,
            whole_word: self.options.whole_word,
            test: self.test(),
        }
    }

    fn regexp_options(&self) -> RegExpQueryOptions<'_> {
        let options = self.literal_options();
        RegExpQueryOptions {
            ignore_case: options.ignore_case,
            whole_word: options.whole_word,
            test: options.test,
        }
    }

    /// Scan the given original-unit range with this query's search mode and
    /// filters. A literal query uses NFKD and optional lowercasing. A regex
    /// uses the same input windows and work bounds as [`super::RegExpCursor`].
    pub fn cursor<'a>(
        &'a self,
        state: &'a EditorState,
        range: Range<usize>,
    ) -> Result<QueryCursor<'a>, RegExpCommandError> {
        Ok(if self.options.regexp {
            QueryCursor::RegExp(StateRegExpCursor::new(
                state,
                &self.search,
                range,
                self.regexp_options(),
            )?)
        } else {
            QueryCursor::Literal(StateSearchCursor::new(
                state,
                &self.unquoted,
                range,
                self.literal_options(),
            )?)
        })
    }

    /// Plan one command without installing search or opening a panel.
    /// Invalid and empty queries return no plan.
    pub fn plan(
        &self,
        target: &dyn SearchTarget,
        command: QueryCommand,
    ) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
        if !self.valid {
            return Ok(None);
        }
        use QueryCommand::*;
        let state = target.state();
        if self.options.regexp {
            let options = self.regexp_options();
            return match command {
                FindNext => find_next_regexp_with_options(target, &self.search, options),
                FindPrevious => find_previous_regexp_with_options(target, &self.search, options),
                ReplaceNext => replace_next_regexp_with_options(
                    target,
                    &self.search,
                    &self.replace,
                    self.options.literal,
                    options,
                ),
                ReplaceAll => replace_all_regexp_command_with_options(
                    state,
                    &self.search,
                    &self.replace,
                    self.options.literal,
                    options,
                ),
                SelectMatches => select_regexp_matches_with_options(state, &self.search, options),
            };
        }
        let options = self.literal_options();
        let query = &self.unquoted;
        Ok(match command {
            FindNext => find_next_with_options(target, query, options),
            FindPrevious => find_previous_with_options(target, query, options),
            ReplaceNext => replace_next_with_options(
                target,
                query,
                &unquote(&self.replace, self.options.literal),
                options,
            ),
            ReplaceAll => replace_all_command_with_options(
                state,
                query,
                &unquote(&self.replace, self.options.literal),
                options,
            ),
            SelectMatches => select_matches_with_options(state, query, options),
        }?)
    }
}

impl fmt::Debug for SearchQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchQuery")
            .field("search", &self.search)
            .field("replace", &self.replace)
            .field("options", &self.options)
            .field("valid", &self.valid)
            .finish_non_exhaustive()
    }
}

// The pinned equality ignores the literal escape flag.
impl PartialEq for SearchQuery {
    fn eq(&self, other: &Self) -> bool {
        self.search == other.search
            && self.replace == other.replace
            && self.options.case_sensitive == other.options.case_sensitive
            && self.options.whole_word == other.options.whole_word
            && self.options.regexp == other.options.regexp
            && match (&self.test, &other.test) {
                (None, None) => true,
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                _ => false,
            }
    }
}

impl Eq for SearchQuery {}

/// A result of a reusable query. Literal matches have no capture list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueryMatch {
    pub range: Range<usize>,
    pub precise: bool,
    pub captures: Vec<Option<Vec<u16>>>,
}

pub enum QueryCursor<'a> {
    Literal(StateSearchCursor<'a>),
    RegExp(StateRegExpCursor<'a>),
}

impl QueryCursor<'_> {
    /// Return a match, or the VM error that terminated a regex scan.
    pub fn try_next(&mut self) -> Result<Option<QueryMatch>, super::RegExpError> {
        Ok(match self {
            Self::Literal(cursor) => cursor.next().map(|hit| QueryMatch {
                range: hit.range,
                precise: hit.precise,
                captures: Vec::new(),
            }),
            Self::RegExp(cursor) => cursor.try_next()?.map(|hit| QueryMatch {
                range: hit.range,
                precise: true,
                captures: hit.captures,
            }),
        })
    }
}

impl Iterator for QueryCursor<'_> {
    type Item = QueryMatch;

    fn next(&mut self) -> Option<Self::Item> {
        self.try_next().ok().flatten()
    }
}

impl FusedIterator for QueryCursor<'_> {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueryCommand {
    FindNext,
    FindPrevious,
    ReplaceNext,
    ReplaceAll,
    SelectMatches,
}

#[derive(Debug)]
pub enum QueryCommandResult {
    Unhandled,
    Update(SearchCommandPlan),
    /// Open or focus the panel. Dispatch the optional state plan first.
    OpenPanel(Option<TransactionPlan>),
}

impl QueryCommand {
    /// Use the installed query. As in the pin, request the panel instead
    /// when the query is absent or invalid. The host performs focus and input.
    pub fn run(
        self,
        target: &dyn SearchTarget,
        input: SearchPanelInput,
    ) -> Result<QueryCommandResult, RegExpCommandError> {
        let state = target.state();
        let Some(query) = stored_query(state).filter(|query| query.is_valid()) else {
            return Ok(QueryCommandResult::OpenPanel(open_search_panel(
                state, input,
            )?));
        };
        Ok(query
            .plan(target, self)?
            .map_or(QueryCommandResult::Unhandled, QueryCommandResult::Update))
    }
}
