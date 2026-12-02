use codemirror_state::{
    Assoc, CharCategory, EditError,
    utf16::{EditorState, SelectionRange, TransactionPlan},
};

use super::{cluster_motion::move_while, move_selection};

/// Move each caret in document order past leading whitespace and the next
/// group of word or non-word clusters. Collapse nonempty ranges to the edge
/// in `direction`. Use the state's word-character rule at each moving head.
/// This command does not use visual bidi order or host atomic ranges.
pub fn cursor_group_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, false, |range| {
        move_group(state, range, direction, GroupStyle::Standard)
    })
}

/// Extend each range by a logical group. Keep the anchor unless the range
/// is undirectional and its endpoints must swap to extend in `direction`.
pub fn select_group_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, true, |range| {
        move_group(state, range, direction, GroupStyle::Standard)
    })
}

/// Move each caret forward over a group and any trailing whitespace, or
/// over just whitespace if it starts there. Collapse nonempty ranges to
/// their end. Like [`cursor_group_logical`], use document order.
pub fn cursor_group_forward_win_logical(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, Assoc::After, false, |range| {
        move_group(state, range, Assoc::After, GroupStyle::Windows)
    })
}

/// Extend each range forward using the Windows rule from
/// [`cursor_group_forward_win_logical`]. Keep the anchor unless an
/// undirectional range needs to swap its endpoints.
pub fn select_group_forward_win_logical(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, Assoc::After, true, |range| {
        move_group(state, range, Assoc::After, GroupStyle::Windows)
    })
}

#[derive(Clone, Copy)]
pub(super) enum GroupStyle {
    Standard,
    Windows,
}

pub(super) fn move_group(
    state: &EditorState,
    start: SelectionRange,
    direction: Assoc,
    style: GroupStyle,
) -> Result<SelectionRange, EditError> {
    let text = state.text();
    let forward = direction == Assoc::After;
    let doc_edge = if forward { text.len() } else { 0 };
    if start.head() == doc_edge {
        return Ok(start);
    }

    let categorizer = state.char_categorizer(start.head());
    let mut category = None;
    move_while(text, start, direction, |cluster| {
        let next = categorizer.category(cluster);
        let take = match (style, category) {
            (_, None) => true,
            (GroupStyle::Standard, Some(CharCategory::Space)) => true,
            (GroupStyle::Windows, _) if next == CharCategory::Space => true,
            (_, Some(current)) => next == current,
        };
        if take {
            category = Some(next);
        }
        Ok(take)
    })
}
