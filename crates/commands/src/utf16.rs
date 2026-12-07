//! Logical movement and editing commands for lossless UTF-16 states.
//!
//! These commands follow CodeMirror Commands 6.11.2. Logical movement uses
//! document order. Layout-backed movement uses host measurements. Plans can
//! carry user-event annotations and reveal requests. The host handles layout,
//! announcement delivery, and key events.

use codemirror_state::{
    Assoc, EditError, Transaction,
    utf16::{
        ChangeSet, EditorSelection, EditorState, SelectionRange, TransactionPlan,
        find_cluster_break,
    },
};

mod cluster_motion;
mod comment;
mod delete;
mod group;
mod indent;
mod line_boundary;
mod lines;
mod motion_atoms;
mod move_line;
pub mod number;
mod selection;
mod subword;
mod syntax_indent;
mod transpose;
mod vertical;

pub use comment::{
    CommentMode, CommentStyle, CommentTokens, comment, comment_tokens, comment_with_language_data,
};
pub use delete::{
    delete_char_backward, delete_char_backward_strict, delete_char_backward_with,
    delete_char_forward, delete_group_backward, delete_group_forward,
    delete_group_forward_win_logical, delete_to_line_end, delete_to_line_start,
    delete_trailing_whitespace,
};
pub use group::{
    GroupGeometry, bidi_group_geometry, bidi_subword_geometry, cursor_group,
    cursor_group_forward_win, cursor_group_forward_win_logical, cursor_group_logical,
    delete_group_forward_win, number_bidi_geometry, select_group, select_group_forward_win,
    select_group_forward_win_logical, select_group_logical,
};
pub use indent::{
    IndentSelection, indent_less, indent_more, indent_selection, indent_selection_with, insert_tab,
};
pub use line_boundary::{
    LineBoundaryGeometry, cursor_line_block_edge, cursor_line_boundary, delete_line_block_edge,
    delete_line_boundary, select_line_block_edge, select_line_boundary, wrapped_block_geometry,
    wrapped_text_geometry,
};
pub use lines::{
    copy_line_down, copy_line_up, delete_line, delete_line_with, insert_newline,
    insert_newline_keep_indent, select_line, split_line,
};
pub use move_line::{move_line_down, move_line_up};
pub use selection::{
    cursor_doc_end, cursor_doc_start, cursor_line_end, cursor_line_start, cursor_matching_bracket,
    select_all, select_doc_end, select_doc_start, select_line_end, select_line_start,
    select_matching_bracket, simplify_selection,
};
pub use subword::{
    SubwordGeometry, cursor_subword, cursor_subword_logical, select_subword, select_subword_logical,
};
pub use syntax_indent::{
    insert_blank_line, insert_blank_line_with, insert_newline_and_indent,
    insert_newline_and_indent_with,
};
pub use transpose::transpose_chars;
pub use vertical::{
    DeleteLineWrap, MeasuredVerticalLayout, PAGE_SCROLL_INTO_VIEW, PageScrollGeometry,
    PageScrollTarget, PageViewport, VerticalGeometry, add_cursor_above, add_cursor_below,
    cursor_line_down, cursor_line_up, cursor_page_at_time, cursor_page_down, cursor_page_up,
    measured_vertical_step, measured_vertical_step_in, select_line_down, select_line_up,
    select_page_down, select_page_up,
};

/// Install the Commands history extension: the immutable history field,
/// grouping policy, and the view handler for historyUndo/historyRedo input.
/// Key bindings are separate, as in the upstream package.
pub fn history(
    config: codemirror_history::utf16::InstalledHistoryConfig,
) -> codemirror_state::utf16::Extension {
    codemirror_state::utf16::Extension::group([
        codemirror_history::utf16::installed_history(config),
        codemirror_view::view::utf16::events::history_before_input(),
    ])
}

/// Move each caret by one visual cluster or collapse a nonempty range to
/// its boundary in `direction`. For left and right commands, derive the
/// direction from the text direction at the main head before calling this.
pub fn cursor_char(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn GroupGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    visual_char(state, direction, false, geometry)
}

/// Extend each range by one cluster from the host's visual walk. Skip atomic
/// ranges and keep the original anchor unless the range is undirectional.
pub fn select_char(
    state: &EditorState,
    direction: Assoc,
    geometry: &mut dyn GroupGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    visual_char(state, direction, true, geometry)
}

fn visual_char(
    state: &EditorState,
    direction: Assoc,
    extend: bool,
    geometry: &mut dyn GroupGeometry,
) -> Result<Option<TransactionPlan>, EditError> {
    let atoms = motion_atoms::MotionAtoms::new(state)?;
    move_selection(state, direction, extend, |range| {
        atoms.skip_walk(range, geometry.move_single_char(range, direction))
    })
}

/// Move each caret by one logical cluster or collapse a nonempty range to
/// its boundary in `direction`. `None` means the command did not change the
/// selection, including the caret association. The plan requests reveal.
pub fn cursor_char_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    logical_char(state, direction, false)
}

/// Move each head by one logical cluster. Keep the anchor, unless an
/// undirectional range's endpoints must swap to extend in `direction`.
/// Ignore association-only differences when testing for a no-op.
pub fn select_char_logical(
    state: &EditorState,
    direction: Assoc,
) -> Result<Option<TransactionPlan>, EditError> {
    logical_char(state, direction, true)
}

fn logical_char(
    state: &EditorState,
    direction: Assoc,
    extend: bool,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection(state, direction, extend, |range| {
        move_head(state, range.head(), direction)
    })
}

fn move_selection(
    state: &EditorState,
    direction: Assoc,
    extend: bool,
    move_range_head: impl FnMut(SelectionRange) -> Result<SelectionRange, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    move_selection_with_assoc(state, direction, extend, !extend, move_range_head)
}

fn move_selection_with_assoc(
    state: &EditorState,
    direction: Assoc,
    extend: bool,
    include_assoc: bool,
    mut move_range_head: impl FnMut(SelectionRange) -> Result<SelectionRange, EditError>,
) -> Result<Option<TransactionPlan>, EditError> {
    let start = state.selection();
    let forward = direction == Assoc::After;
    let mut ranges = Vec::with_capacity(start.ranges().len());
    for &range in start.ranges() {
        let target = if extend {
            let mut range = range;
            if range.undirectional() && (range.head() >= range.anchor()) != forward {
                range = SelectionRange::new(range.head(), range.anchor());
            }
            let head = move_range_head(range)?;
            EditorSelection::range(
                range.anchor(),
                head.head(),
                head.goal_column(),
                head.bidi_level().filter(|&level| level != 0),
                head.assoc(),
            )
        } else if range.is_empty() {
            move_range_head(range)?
        } else {
            EditorSelection::cursor(
                if forward { range.to() } else { range.from() },
                None,
                None,
                None,
            )
        };
        ranges.push(target);
    }
    let selection = EditorSelection::new(ranges, start.main_index())?;
    if selection.equals(start, include_assoc) {
        return Ok(None);
    }
    Ok(Some(plan_with_selection(
        ChangeSet::of(state.text().len(), [])?,
        selection,
        "select",
        true,
    )))
}

fn plan_with_selection(
    changes: ChangeSet,
    selection: EditorSelection,
    event: &str,
    scroll_into_view: bool,
) -> TransactionPlan {
    TransactionPlan {
        selection: Some(selection),
        annotations: vec![Transaction::user_event_annotation().of(event.into())],
        scroll_into_view,
        ..TransactionPlan::new(changes)
    }
}

fn move_head(
    state: &EditorState,
    head: usize,
    direction: Assoc,
) -> Result<SelectionRange, EditError> {
    let text = state.text();
    let line = text.line_at(head).ok_or(EditError::InvalidSelection)?;
    let at = match direction {
        Assoc::Before if head == line.range.start => head.saturating_sub(1),
        Assoc::After if head == line.range.end => (head + 1).min(text.len()),
        _ => {
            let within = head - line.range.start;
            let next = find_cluster_break(&line.text.to_units(), within, direction, true)
                .ok_or(EditError::InvalidSelection)?;
            line.range.start + next
        }
    };
    let assoc = match direction {
        Assoc::Before => Assoc::After,
        Assoc::After => Assoc::Before,
    };
    Ok(EditorSelection::cursor(at, Some(assoc), None, None))
}
