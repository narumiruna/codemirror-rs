//! Literal search commands from `@codemirror/search` 6.7.3.

use std::ops::Range;

use codemirror_state::{
    Assoc, EditError,
    utf16::{
        ChangeSet, ChangeSpec, EditorSelection, EditorState, SelectionRange, StateEffect,
        TextInput, TransactionPlan,
    },
};

use super::{
    LiteralQueryOptions, SearchMatch, SearchTarget, StateSearchCursor, announce, fallback_table,
    match_scroll,
    normalized::{NormalizedScan, ScanMode, normalize_query},
    query::CandidateFilter,
};

const REVERSE_CHUNK_SIZE: usize = 10_000;

/// A command's edit, selection, and user event. Apply `transaction` to the
/// starting state. The host dispatches the edit and handles scrolling.
#[derive(Debug)]
pub struct SearchCommandPlan {
    pub transaction: TransactionPlan,
    pub user_event: &'static str,
}

impl SearchCommandPlan {
    pub(super) fn navigation(
        target: &dyn SearchTarget,
        changes: ChangeSet,
        selection: Option<EditorSelection>,
        mut effects: Vec<StateEffect>,
        user_event: &'static str,
    ) -> Self {
        if let Some(selection) = &selection {
            effects.push(match_scroll::effect(target, selection.main()));
        }
        Self {
            transaction: TransactionPlan {
                selection,
                effects,
                ..TransactionPlan::new(changes)
            },
            user_event,
        }
    }

    /// The range of the plan's explicit reveal. A custom callback can return
    /// a different effect, in which case this method returns `None`.
    pub fn scroll_target(&self) -> Option<SelectionRange> {
        self.transaction.effects.iter().rev().find_map(|e| {
            e.get(&match_scroll::MATCH_REVEAL)
                .map(|target| target.range)
        })
    }
}

/// Select the first normalized literal match after the main selection's end.
/// If necessary, wrap once, scanning the prefix through that endpoint plus
/// the query's original unit length (clipped to the document). Select even
/// imprecise matches. Return `None` for an empty query or no match.
///
/// Pass literal UTF-16 units, with LF for stored line breaks. The command
/// uses NFKD and optional lowercasing; it does not expand escapes.
pub fn find_next(
    target: &dyn SearchTarget,
    query: &[u16],
    ignore_case: bool,
) -> Result<Option<SearchCommandPlan>, EditError> {
    find_next_with_options(
        target,
        query,
        LiteralQueryOptions {
            ignore_case,
            ..LiteralQueryOptions::default()
        },
    )
}

/// Like [`find_next`], with the same candidate options in the initial and wrap windows.
pub fn find_next_with_options(
    target: &dyn SearchTarget,
    query: &[u16],
    options: LiteralQueryOptions<'_>,
) -> Result<Option<SearchCommandPlan>, EditError> {
    let state = target.state();
    let at = state.selection().main().to();
    plan_find(target, next_match(state, query, options, at..at))
}

/// Select the last overlapping normalized literal match before the main
/// selection's start. Search backward in 10,000-unit steps, with each window
/// extended to the left by the original query length. If there is no match,
/// wrap to the end and stop at the selection start minus that length (but not
/// before the start of the document).
///
/// As with [`find_next`], use literal UTF-16 units and select imprecise hits.
/// Return `None` for an empty query or no match.
pub fn find_previous(
    target: &dyn SearchTarget,
    query: &[u16],
    ignore_case: bool,
) -> Result<Option<SearchCommandPlan>, EditError> {
    find_previous_with_options(
        target,
        query,
        LiteralQueryOptions {
            ignore_case,
            ..LiteralQueryOptions::default()
        },
    )
}

/// Like [`find_previous`], with candidate options applied in each reverse window,
/// including after wrapping. A rejected hit does not end the window search.
pub fn find_previous_with_options(
    target: &dyn SearchTarget,
    query: &[u16],
    options: LiteralQueryOptions<'_>,
) -> Result<Option<SearchCommandPlan>, EditError> {
    if query.is_empty() {
        return Ok(None);
    }
    let state = target.state();
    let text = state.text();
    let at = state.selection().main().from();
    let normalized = normalize_query(query, options.ignore_case);
    let fallback = fallback_table(&normalized);
    let mut scan = NormalizedScan::new(options.ignore_case);
    let mut last_in_range = |from: usize, mut to: usize| loop {
        let start = to
            .saturating_sub(REVERSE_CHUNK_SIZE)
            .saturating_sub(query.len())
            .max(from);
        let mut units = text
            .iter_units(start..to)
            .expect("valid search window")
            .peekable();
        let mut pos = start;
        // Use the same candidate test as the forward cursor, but keep accepted
        // overlaps when scanning for the last hit in this window.
        let mut filter = CandidateFilter::new(state, start..to, options);
        let hit = scan.scan(
            &mut units,
            &mut pos,
            &normalized,
            &fallback,
            ScanMode::LastOverlapping,
            |hit| filter.matches(hit),
        );
        if hit.is_some() || start == from {
            return hit;
        }
        to -= REVERSE_CHUNK_SIZE;
    };
    let hit = last_in_range(0, at)
        .or_else(|| last_in_range(at.saturating_sub(query.len()), text.len()))
        .filter(|hit| hit.range != (at..at));
    plan_find(target, hit)
}

/// Search from the main selection's start with the same wrap rule as
/// [`find_next`]. Replace the first hit if it is precise and equals the main
/// selection's bounds. Then look for the next hit in the original document
/// and map its selection through the replacement. If the first hit is
/// imprecise, move past it without editing. Otherwise, if the first hit was
/// not selected, select it without editing.
///
/// If there is a first hit but no following hit after a skip or replacement,
/// still return a plan. It has no explicit selection or scroll request.
/// An empty query or no first hit returns `None`.
///
/// Query and replacement are literal units, with no escape or template
/// expansion. Parse the replacement with the state's line separator.
/// Return `None` in a read-only state. The host checks other edit permissions.
///
/// # Errors
///
/// Return [`EditError::LengthOverflow`] if the replacement makes the
/// document too long.
pub fn replace_next(
    target: &dyn SearchTarget,
    query: &[u16],
    replacement: &[u16],
    ignore_case: bool,
) -> Result<Option<SearchCommandPlan>, EditError> {
    replace_next_with_options(
        target,
        query,
        replacement,
        LiteralQueryOptions {
            ignore_case,
            ..LiteralQueryOptions::default()
        },
    )
}

/// Like [`replace_next`], with candidate options applied to the current and
/// following matches. All tests read the starting state, even after an edit is planned.
pub fn replace_next_with_options(
    target: &dyn SearchTarget,
    query: &[u16],
    replacement: &[u16],
    options: LiteralQueryOptions<'_>,
) -> Result<Option<SearchCommandPlan>, EditError> {
    let state = target.state();
    if state.read_only() {
        return Ok(None);
    }
    let text = state.text();
    let main = state.selection().main();
    let current = main.from()..main.to();
    let Some(hit) = next_match(state, query, options, current.start..current.start) else {
        return Ok(None);
    };
    let replace = hit.precise && hit.range == current;
    let changes = if replace {
        state.changes(&[ChangeSpec {
            range: hit.range.clone(),
            insert: TextInput::Units(replacement),
        }])?
    } else {
        ChangeSet::of(text.len(), [])?
    };
    let next = if replace || !hit.precise {
        next_match(state, query, options, hit.range)
    } else {
        Some(hit)
    };
    let mut effects = Vec::new();
    if replace {
        effects.push(announce::replaced(state, current.start));
    }
    let selection = if let Some(hit) = next {
        effects.push(announce::matched(state, &hit.range)?);
        Some(select(hit).map(&changes, Assoc::Before)?)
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

fn plan_find(
    target: &dyn SearchTarget,
    hit: Option<SearchMatch>,
) -> Result<Option<SearchCommandPlan>, EditError> {
    let Some(hit) = hit else { return Ok(None) };
    let state = target.state();
    let effect = announce::matched(state, &hit.range)?;
    Ok(Some(SearchCommandPlan::navigation(
        target,
        ChangeSet::of(state.text().len(), [])?,
        Some(select(hit)),
        vec![effect],
        "select.search",
    )))
}

fn select(hit: SearchMatch) -> EditorSelection {
    EditorSelection::single(hit.range.start, hit.range.end)
}

fn next_match(
    state: &EditorState,
    query: &[u16],
    options: LiteralQueryOptions<'_>,
    current: Range<usize>,
) -> Option<SearchMatch> {
    if query.is_empty() {
        return None;
    }
    let text = state.text();
    // Only the first hit of each cursor is used. This is also the first hit
    // of the pinned overlapping iterator on a fresh window.
    let first = |range| {
        StateSearchCursor::new(state, query, range, options)
            .expect("valid search window")
            .next()
    };
    first(current.end..text.len())
        .or_else(|| first(0..text.len().min(current.start.saturating_add(query.len()))))
        .filter(|hit| hit.range != current)
}
