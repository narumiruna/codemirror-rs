//! Regex commands from `@codemirror/search` 6.7.3.

use std::{fmt, ops::Range};

use codemirror_state::{
    Assoc, EditError,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, SelectionRange, TransactionPlan},
};

use super::{
    RegExpCursor, RegExpError, RegExpMatch, SearchCommandPlan, SearchTarget, announce,
    query::unquote,
    regexp_query::{RegExpFilter, RegExpQueryOptions, StateRegExpCursor},
};

const MATCH_LIMIT: usize = 1000;
const REVERSE_CHUNK: usize = 10_000;
const REVERSE_MARGIN: usize = 10;
const DOLLAR: u16 = b'$' as u16;
const AMPERSAND: u16 = b'&' as u16;
const ZERO: u16 = b'0' as u16;
const NINE: u16 = b'9' as u16;

/// Failure while planning a lossless regex search command.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RegExpCommandError {
    Search(RegExpError),
    Edit(EditError),
}

impl fmt::Display for RegExpCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Search(error) => error.fmt(f),
            Self::Edit(error) => write!(f, "could not plan a regex command: {error:?}"),
        }
    }
}

impl std::error::Error for RegExpCommandError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Search(error) => Some(error),
            Self::Edit(_) => None,
        }
    }
}

impl From<RegExpError> for RegExpCommandError {
    fn from(error: RegExpError) -> Self {
        Self::Search(error)
    }
}

impl From<EditError> for RegExpCommandError {
    fn from(error: EditError) -> Self {
        Self::Edit(error)
    }
}

/// Select the next regex match after the main selection's end, or
/// wrap to the prefix ending there. Unlike literal navigation, a regex can
/// select an empty match at the current position. Return `None` for an empty
/// pattern or no match. Report an error for an invalid or unsupported pattern.
pub fn find_next_regexp(
    target: &dyn SearchTarget,
    pattern: &[u16],
    ignore_case: bool,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    find_next_regexp_with_options(
        target,
        pattern,
        RegExpQueryOptions {
            ignore_case,
            ..RegExpQueryOptions::default()
        },
    )
}

/// Run [`find_next_regexp`] with whole-word or custom match tests.
pub fn find_next_regexp_with_options(
    target: &dyn SearchTarget,
    pattern: &[u16],
    options: RegExpQueryOptions<'_>,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    find_regexp(target, pattern, options, true)
}

/// Select the previous regex match before the main selection's start,
/// or wrap into the suffix starting there. Search in widening windows, as
/// in the pinned command. Use the same error and no-match policy as
/// [`find_next_regexp`].
pub fn find_previous_regexp(
    target: &dyn SearchTarget,
    pattern: &[u16],
    ignore_case: bool,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    find_previous_regexp_with_options(
        target,
        pattern,
        RegExpQueryOptions {
            ignore_case,
            ..RegExpQueryOptions::default()
        },
    )
}

/// Run [`find_previous_regexp`] with whole-word or custom match tests.
pub fn find_previous_regexp_with_options(
    target: &dyn SearchTarget,
    pattern: &[u16],
    options: RegExpQueryOptions<'_>,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    find_regexp(target, pattern, options, false)
}

fn find_regexp(
    target: &dyn SearchTarget,
    pattern: &[u16],
    options: RegExpQueryOptions<'_>,
    forward: bool,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    if pattern.is_empty() {
        return Ok(None);
    }
    let state = target.state();
    let main = state.selection().main();
    let length = state.text().len();
    let mut scan = CommandScan::new(state, pattern, options)?;
    let hit = if forward {
        scan.next_match(main.to()..main.to())?
    } else if let Some(hit) = scan.previous_in(0..main.from())? {
        Some(hit)
    } else {
        scan.previous_in(main.from()..length)?
    };
    let Some(hit) = hit else { return Ok(None) };
    Ok(Some(SearchCommandPlan::navigation(
        target,
        ChangeSet::of(length, [])?,
        Some(selection(&hit)),
        vec![announce::matched(state, &hit.range)?],
        "select.search",
    )))
}

/// Select the next regex match at or after the main selection start,
/// or wrap to the prefix ending there. If the first match equals the current
/// selection, replace it and map the following selection through that edit.
/// Expand replacement tokens as in [`replace_all_regexp_command`].
///
/// Return `None` in read-only states, for an empty pattern, or for no match.
/// Return an error for an invalid or unsupported pattern or edit.
pub fn replace_next_regexp(
    target: &dyn SearchTarget,
    pattern: &[u16],
    replacement: &[u16],
    ignore_case: bool,
    literal_replacement: bool,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    replace_next_regexp_with_options(
        target,
        pattern,
        replacement,
        literal_replacement,
        RegExpQueryOptions {
            ignore_case,
            ..RegExpQueryOptions::default()
        },
    )
}

/// Run [`replace_next_regexp`] with whole-word or custom match tests.
/// Test the following match in the original state before mapping its range.
pub fn replace_next_regexp_with_options(
    target: &dyn SearchTarget,
    pattern: &[u16],
    replacement: &[u16],
    literal_replacement: bool,
    options: RegExpQueryOptions<'_>,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    let state = target.state();
    if state.read_only() || pattern.is_empty() {
        return Ok(None);
    }
    let length = state.text().len();
    let main = state.selection().main();
    let mut scan = CommandScan::new(state, pattern, options)?;
    let Some(first) = scan.next_match(main.from()..main.from())? else {
        return Ok(None);
    };
    let mut effects = Vec::new();
    let (changes, next) = if first.range == (main.from()..main.to()) {
        effects.push(announce::replaced(state, first.range.start));
        let template = unquote(replacement, literal_replacement);
        let insert = state.to_text(&expand_replacement(&template, &first.captures))?;
        let next = scan.next_match(first.range.clone())?;
        (
            ChangeSet::of(length, [Change::new(first.range, insert)])?,
            next,
        )
    } else {
        (ChangeSet::of(length, [])?, Some(first))
    };
    let selection = if let Some(hit) = next {
        effects.push(announce::matched(state, &hit.range)?);
        Some(selection(&hit).map(&changes, Assoc::Before)?)
    } else {
        None
    };
    Ok(Some(SearchCommandPlan::navigation(
        target,
        changes,
        selection,
        effects,
        "input.replace",
    )))
}

fn selection(hit: &RegExpMatch) -> EditorSelection {
    EditorSelection::single(hit.range.start, hit.range.end)
}

struct CommandScan<'a> {
    state: &'a EditorState,
    cursor: RegExpCursor<'a>,
    options: RegExpQueryOptions<'a>,
}

impl<'a> CommandScan<'a> {
    fn new(
        state: &'a EditorState,
        pattern: &[u16],
        options: RegExpQueryOptions<'a>,
    ) -> Result<Self, RegExpError> {
        let cursor = RegExpCursor::compiled(state.text(), pattern, options.ignore_case)?;
        Ok(Self {
            state,
            cursor,
            options,
        })
    }

    // Reuse the compiled pattern, but resolve the position-dependent word
    // rule for each search window, as the reference query does.
    fn window(
        &mut self,
        range: Range<usize>,
    ) -> impl Iterator<Item = Result<RegExpMatch, RegExpError>> + '_ {
        self.cursor.restart(range);
        let filter = RegExpFilter::new(self.state, self.options);
        std::iter::from_fn(move || filter.next(&mut self.cursor).transpose())
    }

    fn next_match(&mut self, current: Range<usize>) -> Result<Option<RegExpMatch>, RegExpError> {
        if let Some(hit) = self.window(current.end..self.state.text().len()).next() {
            return hit.map(Some);
        }
        self.window(0..current.start).next().transpose()
    }

    fn previous_in(&mut self, window: Range<usize>) -> Result<Option<RegExpMatch>, RegExpError> {
        let mut width = REVERSE_CHUNK;
        loop {
            let start = window.end.saturating_sub(width).max(window.start);
            let hit = self
                .window(start..window.end)
                .try_fold(None, |_, hit| hit.map(Some))?;
            if start == window.start
                || hit
                    .as_ref()
                    .is_some_and(|hit| hit.range.start > start + REVERSE_MARGIN)
            {
                return Ok(hit);
            }
            width = width.saturating_add(REVERSE_CHUNK);
        }
    }
}

/// Replace all matches in the original document using [`RegExpCursor`].
/// Return `None` for an empty pattern or no matches. Keep same-text edits and
/// still return a plan when all matches and replacements are empty. The state
/// maps the old selection through the edit. There is no scroll request.
///
/// Pass a raw UTF-16 pattern. Unless `literal_replacement` is true, unquote
/// `\n`, `\r`, `\t`, and `\\` in the replacement before expanding templates.
/// In either mode, `$$` inserts a dollar, `$&` inserts the full match, and a
/// dollar followed by ASCII digits uses the longest valid nonzero capture
/// prefix. An unset capture inserts `undefined`. Other dollar forms stay
/// literal. Captures use LF for stored breaks. Parse each expanded replacement
/// with the state's line separator. Return `None` in read-only states.
///
/// # Errors
///
/// Return a search error for invalid or unsupported patterns, or an edit
/// error if the resulting text is too long.
pub fn replace_all_regexp_command(
    target: &dyn SearchTarget,
    pattern: &[u16],
    replacement: &[u16],
    ignore_case: bool,
    literal_replacement: bool,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    replace_all_regexp_command_with_options(
        target.state(),
        pattern,
        replacement,
        literal_replacement,
        RegExpQueryOptions {
            ignore_case,
            ..RegExpQueryOptions::default()
        },
    )
}

/// Run [`replace_all_regexp_command`] with whole-word or custom match tests.
pub fn replace_all_regexp_command_with_options(
    state: &EditorState,
    pattern: &[u16],
    replacement: &[u16],
    literal_replacement: bool,
    options: RegExpQueryOptions<'_>,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    if state.read_only() || pattern.is_empty() {
        return Ok(None);
    }
    let text = state.text();
    let mut hits = StateRegExpCursor::new(state, pattern, 0..text.len(), options)?;
    let template = unquote(replacement, literal_replacement);
    let mut changes = Vec::new();
    while let Some(hit) = hits.try_next()? {
        let insert = state.to_text(&expand_replacement(&template, &hit.captures))?;
        changes.push(Change::new(hit.range, insert));
    }
    if changes.is_empty() {
        return Ok(None);
    }
    let effect = announce::replaced_all(state, changes.len());
    let mut transaction = TransactionPlan::new(ChangeSet::of(text.len(), changes)?);
    transaction.effects.push(effect);
    Ok(Some(SearchCommandPlan {
        transaction,
        user_event: "input.replace.all",
    }))
}

/// Select every match of a raw UTF-16 pattern using [`RegExpCursor`]. Make the
/// first match primary and do not request a scroll. Return `None` for an empty
/// pattern, no matches, or more than 1,000 matches.
///
/// # Errors
///
/// Return a search error for invalid or unsupported patterns.
pub fn select_regexp_matches(
    target: &dyn SearchTarget,
    pattern: &[u16],
    ignore_case: bool,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    select_regexp_matches_with_options(
        target.state(),
        pattern,
        RegExpQueryOptions {
            ignore_case,
            ..RegExpQueryOptions::default()
        },
    )
}

/// Run [`select_regexp_matches`] with whole-word or custom match tests.
pub fn select_regexp_matches_with_options(
    state: &EditorState,
    pattern: &[u16],
    options: RegExpQueryOptions<'_>,
) -> Result<Option<SearchCommandPlan>, RegExpCommandError> {
    if pattern.is_empty() {
        return Ok(None);
    }
    let text = state.text();
    let mut ranges = Vec::new();
    let mut hits = StateRegExpCursor::new(state, pattern, 0..text.len(), options)?;
    while let Some(hit) = hits.try_next()? {
        if ranges.len() == MATCH_LIMIT {
            return Ok(None);
        }
        ranges.push(SelectionRange::new(hit.range.start, hit.range.end));
    }
    if ranges.is_empty() {
        return Ok(None);
    }
    Ok(Some(SearchCommandPlan {
        transaction: TransactionPlan {
            selection: Some(EditorSelection::new(ranges, 0)?),
            ..TransactionPlan::new(ChangeSet::of(text.len(), [])?)
        },
        user_event: "select.search.matches",
    }))
}

fn expand_replacement(mut rest: &[u16], captures: &[Option<Vec<u16>>]) -> Vec<u16> {
    let mut output = Vec::with_capacity(rest.len());
    while let Some((&unit, tail)) = rest.split_first() {
        rest = tail;
        if unit != DOLLAR {
            output.push(unit);
            continue;
        }
        match rest {
            [DOLLAR, tail @ ..] => {
                output.push(DOLLAR);
                rest = tail;
            }
            [AMPERSAND, tail @ ..] => {
                output.extend_from_slice(captures[0].as_deref().expect("full match"));
                rest = tail;
            }
            _ => {
                if let Some((len, index)) = capture_prefix(rest, captures.len()) {
                    match &captures[index] {
                        Some(capture) => output.extend_from_slice(capture),
                        None => output.extend("undefined".encode_utf16()),
                    }
                    rest = &rest[len..];
                } else {
                    output.push(DOLLAR);
                }
            }
        }
    }
    output
}

fn capture_prefix(rest: &[u16], count: usize) -> Option<(usize, usize)> {
    let (mut number, mut prefix) = (0usize, None);
    for (index, &digit) in rest
        .iter()
        .take_while(|&&u| (ZERO..=NINE).contains(&u))
        .enumerate()
    {
        number = number
            .saturating_mul(10)
            .saturating_add(usize::from(digit - ZERO));
        // Adding more digits cannot turn an out-of-range number into a slot.
        if number >= count {
            break;
        }
        if number != 0 {
            prefix = Some((index + 1, number));
        }
    }
    prefix
}
