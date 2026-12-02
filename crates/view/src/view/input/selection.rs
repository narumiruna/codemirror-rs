//! Selection-only input from CodeMirror view 6.44.0.
//! See `docs/licenses/codemirror-view.txt`.

use std::{ops::Range, time::Duration};

use crate::{EditError, EditorSelection, EditorState, SelectionRange, Transaction};

use super::super::pointer_selection::avoid_atoms;

/// A host input that can explain a later selection observation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionOrigin {
    Keyboard,
    /// A pointer or touch event.
    Pointer,
}

/// A primary selection observed by the host, without a text edit.
#[derive(Clone, Copy, Debug)]
pub struct ObservedSelection<'a> {
    /// Document coordinates in UTF-8 bytes, with any host caret association.
    pub range: SelectionRange,
    pub focused: bool,
    /// Whether the host's editor surface is editable, independent of the
    /// state's read-only policy.
    pub editable: bool,
    /// An active composition retains the previous secondary ranges.
    pub composing: bool,
    /// The most recent keyboard, pointer, or touch origin and its age.
    /// Use `None` when the host did not record an origin.
    pub last_origin: Option<(SelectionOrigin, Duration)>,
    /// Atomic ranges in host traversal order. Only recent pointer input uses them.
    pub atoms: &'a [Range<usize>],
}

/// Plan a selection-only transaction against the current state. Ignore an
/// unfocused editable surface or an unchanged primary anchor and head.
/// Read-only state alone does not prevent selection.
///
/// Origins less than 50 ms old affect the result. Keyboard input requests
/// a reveal with `select`. Pointer or touch input skips atomic ranges and
/// uses `select.pointer` without requesting a reveal. Other observations use
/// `select` without a reveal. Compare the endpoints before skipping atoms.
///
/// Reject selection endpoints inside a UTF-8 scalar or raw CRLF ending. The host maps
/// its native selection, reports focus, and dispatches against the same state.
/// This does not detect input or invoke text input handlers.
pub fn plan_observed_selection(
    state: &EditorState,
    input: ObservedSelection<'_>,
) -> Result<Option<Transaction>, EditError> {
    if input.editable && !input.focused {
        return Ok(None);
    }
    let text = state.text();
    let boundary = |at| text.is_char_boundary(at) && !text.splits_raw_crlf(at);
    if !boundary(input.range.anchor()) || !boundary(input.range.head()) {
        return Err(EditError::InvalidSelection);
    }
    let original = state.selection();
    let mut selection = if input.composing && original.ranges().len() > 1 {
        original.replace_range(original.main_index(), input.range)?
    } else {
        EditorSelection::new(vec![input.range], 0)?
    };
    let before = original.main();
    let after = selection.main();
    if before.anchor() == after.anchor() && before.head() == after.head() {
        return Ok(None);
    }
    selection.check(boundary)?;
    let origin = input
        .last_origin
        .filter(|(_, age)| *age < Duration::from_millis(50))
        .map(|(origin, _)| origin);
    let mut event = "select";
    if origin == Some(SelectionOrigin::Pointer) {
        selection = avoid_atoms(text, selection, input.atoms)?;
        event = "select.pointer";
    }
    let transaction = Transaction::default()
        .with_selection(selection)
        .with_user_event(event);
    Ok(Some(if origin == Some(SelectionOrigin::Keyboard) {
        transaction.with_scroll_into_view()
    } else {
        transaction
    }))
}
