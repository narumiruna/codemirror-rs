//! Headless literal search commands from `@codemirror/search` 6.7.3.

use std::ops::Range;

use codemirror_state::{
    Assoc, EditError,
    utf16::{
        ChangeSet, ChangeSpec, EditorSelection, EditorState, SelectionRange, Text, TextInput,
        TransactionPlan,
    },
};

use super::{SearchCursor, SearchMatch};

/// A command's edit, selection, and user event. Apply `transaction` to the
/// starting state. The host dispatches the edit and handles scrolling.
#[derive(Debug)]
pub struct SearchCommandPlan {
    pub transaction: TransactionPlan,
    pub user_event: &'static str,
}

impl SearchCommandPlan {
    fn new(
        changes: ChangeSet,
        selection: Option<EditorSelection>,
        user_event: &'static str,
    ) -> Self {
        Self {
            transaction: TransactionPlan {
                changes,
                scroll_into_view: selection.is_some(),
                selection,
            },
            user_event,
        }
    }

    /// The default range to reveal, in the document after the edit. `None`
    /// means the command does not request a scroll.
    pub fn scroll_target(&self) -> Option<SelectionRange> {
        self.transaction
            .selection
            .as_ref()
            .filter(|_| self.transaction.scroll_into_view)
            .map(EditorSelection::main)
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
    state: &EditorState,
    query: &[u16],
    ignore_case: bool,
) -> Result<Option<SearchCommandPlan>, EditError> {
    let text = state.text();
    let at = state.selection().main().to();
    let Some(hit) = next_match(text, query, ignore_case, at..at) else {
        return Ok(None);
    };
    Ok(Some(SearchCommandPlan::new(
        ChangeSet::of(text.len(), [])?,
        Some(select(hit)),
        "select.search",
    )))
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
/// The host checks edit permissions before running this command.
///
/// # Errors
///
/// Return [`EditError::LengthOverflow`] if the replacement makes the
/// document too long.
pub fn replace_next(
    state: &EditorState,
    query: &[u16],
    replacement: &[u16],
    ignore_case: bool,
) -> Result<Option<SearchCommandPlan>, EditError> {
    let text = state.text();
    let main = state.selection().main();
    let current = main.from()..main.to();
    let Some(hit) = next_match(text, query, ignore_case, current.start..current.start) else {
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
        next_match(text, query, ignore_case, hit.range)
    } else {
        Some(hit)
    };
    let selection = next
        .map(|hit| select(hit).map(&changes, Assoc::Before))
        .transpose()?;
    Ok(Some(SearchCommandPlan::new(
        changes,
        selection,
        "input.replace",
    )))
}

fn select(hit: SearchMatch) -> EditorSelection {
    EditorSelection::single(hit.range.start, hit.range.end)
}

fn next_match(
    text: &Text,
    query: &[u16],
    ignore_case: bool,
    current: Range<usize>,
) -> Option<SearchMatch> {
    if query.is_empty() {
        return None;
    }
    // Only the first hit of each cursor is used. This is also the first hit
    // of the pinned overlapping iterator on a fresh window.
    let first = |range| {
        SearchCursor::in_range_normalized(text, query, range, ignore_case)
            .expect("valid search window")
            .next()
    };
    first(current.end..text.len())
        .or_else(|| first(0..text.len().min(current.start.saturating_add(query.len()))))
        .filter(|hit| hit.range != current)
}
