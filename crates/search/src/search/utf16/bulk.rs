//! Headless literal bulk commands from `@codemirror/search` 6.7.3.

use codemirror_state::{
    EditError,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, SelectionRange, TransactionPlan},
};

use super::{LiteralQueryOptions, SearchCommandPlan, StateSearchCursor, announce};

const MATCH_LIMIT: usize = 1000;

/// Replace all precise, non-overlapping normalized literal matches in one edit.
/// The state maps the current selection through the edit; there is no scroll
/// request. Keep replacements that insert the same text. Return `None` when
/// there are no precise matches, including for an empty query.
///
/// Pass literal UTF-16 units, with LF for stored breaks in the query. The
/// replacement is parsed with the state's line separator. Neither input
/// expands escapes or templates. Return `None` in a read-only state. The host
/// checks other edit permissions.
///
/// # Errors
///
/// Return [`EditError::LengthOverflow`] if the resulting text is too long.
pub fn replace_all_command(
    state: &EditorState,
    query: &[u16],
    replacement: &[u16],
    ignore_case: bool,
) -> Result<Option<SearchCommandPlan>, EditError> {
    replace_all_command_with_options(
        state,
        query,
        replacement,
        LiteralQueryOptions {
            ignore_case,
            ..LiteralQueryOptions::default()
        },
    )
}

/// Like [`replace_all_command`], with candidate options applied before
/// checking each accepted match for precision.
pub fn replace_all_command_with_options(
    state: &EditorState,
    query: &[u16],
    replacement: &[u16],
    options: LiteralQueryOptions<'_>,
) -> Result<Option<SearchCommandPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let text = state.text();
    let mut hits = StateSearchCursor::new(state, query, 0..text.len(), options)?
        .filter(|hit| hit.precise)
        .peekable();
    if hits.peek().is_none() {
        return Ok(None);
    }
    let insert = state.to_text(replacement)?;
    let mut count = 0;
    let changes = ChangeSet::of(
        text.len(),
        hits.map(|hit| {
            count += 1;
            Change::new(hit.range, insert.clone())
        }),
    )?;
    let mut plan = plan(changes, None, "input.replace.all");
    plan.transaction
        .effects
        .push(announce::replaced_all(state, count));
    Ok(Some(plan))
}

/// Select every non-overlapping normalized literal match, including imprecise
/// hits. Make the first match primary and do not request a scroll. Return
/// `None` for an empty query, no matches, or more than 1,000 matches.
///
/// Pass literal UTF-16 units, with LF for stored breaks. Like [`super::find_next`],
/// this does not expand escapes.
pub fn select_matches(
    state: &EditorState,
    query: &[u16],
    ignore_case: bool,
) -> Result<Option<SearchCommandPlan>, EditError> {
    select_matches_with_options(
        state,
        query,
        LiteralQueryOptions {
            ignore_case,
            ..LiteralQueryOptions::default()
        },
    )
}

/// Like [`select_matches`], counting only matches accepted by the candidate options.
pub fn select_matches_with_options(
    state: &EditorState,
    query: &[u16],
    options: LiteralQueryOptions<'_>,
) -> Result<Option<SearchCommandPlan>, EditError> {
    select_all(state, query, options, MATCH_LIMIT, None)
}

/// Select all non-overlapping matches of the sole nonempty selection, without
/// requesting a scroll. Read the selected UTF-16 units with the state's
/// output separator, then search with NFKD, case sensitivity, and LF for
/// stored breaks. Do not expand escapes. Include imprecise hits.
///
/// Make the match at the original start primary, or use the first match if
/// none starts there. Return `None` for an empty or multiple selection or more
/// than 1,001 matches.
///
/// # Errors
///
/// Return [`EditError::InvalidSelection`] if the selected text has no match,
/// as when a configured separator renders a stored break differently from
/// the search cursor. The pinned command throws when given no match ranges.
pub fn select_selection_matches(
    state: &EditorState,
) -> Result<Option<SearchCommandPlan>, EditError> {
    let selection = state.selection();
    let main = selection.main();
    if selection.ranges().len() != 1 || main.is_empty() {
        return Ok(None);
    }
    let query = state.slice_doc(main.from()..main.to())?;
    select_all(
        state,
        &query,
        LiteralQueryOptions::default(),
        MATCH_LIMIT + 1,
        Some(main.from()),
    )
}

fn select_all(
    state: &EditorState,
    query: &[u16],
    options: LiteralQueryOptions<'_>,
    limit: usize,
    original_start: Option<usize>,
) -> Result<Option<SearchCommandPlan>, EditError> {
    let text = state.text();
    let mut ranges = Vec::new();
    let mut main = 0;
    for hit in StateSearchCursor::new(state, query, 0..text.len(), options)? {
        if ranges.len() == limit {
            return Ok(None);
        }
        if original_start == Some(hit.range.start) {
            main = ranges.len();
        }
        ranges.push(SelectionRange::new(hit.range.start, hit.range.end));
    }
    // Only the query command checks for no hits before making a selection.
    if ranges.is_empty() && original_start.is_none() {
        return Ok(None);
    }
    let selection = EditorSelection::new(ranges, main)?;
    Ok(Some(plan(
        ChangeSet::of(text.len(), [])?,
        Some(selection),
        "select.search.matches",
    )))
}

fn plan(
    changes: ChangeSet,
    selection: Option<EditorSelection>,
    user_event: &'static str,
) -> SearchCommandPlan {
    SearchCommandPlan {
        transaction: TransactionPlan {
            selection,
            ..TransactionPlan::new(changes)
        },
        user_event,
    }
}
