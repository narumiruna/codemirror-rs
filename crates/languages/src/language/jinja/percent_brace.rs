//! Shared input handler from `@codemirror/lang-jinja` 6.0.1 and
//! `@codemirror/lang-liquid` 6.3.4. See their MIT notices in `docs/licenses/`.

use std::{ops::Range, sync::LazyLock};

use codemirror_view::view::utf16::{InputHandling, input_handler};

use crate::{
    Change, ChangeSet, EditError, EditorState, RangeEdit, SelectionRange, Transaction,
    view::input::InputChange,
};

/// Build the typing transaction for `%` at the main caret between `{}`.
///
/// Use this for text input, not paste. The host selects when to call it and
/// handles composition. Return `None` to let the host handle ordinary input.
/// When handled, replace every selection with `%%` and put each caret between
/// the percent signs, even when a secondary selection is not between braces.
pub fn close_percent_brace(
    state: &EditorState,
    typed: &str,
) -> Result<Option<Transaction>, EditError> {
    close_percent_brace_in(state, 0..state.text().len(), typed)
}

/// Like [`close_percent_brace`], within a host-selected UTF-8 byte range.
///
/// The scope must contain both braces at the main caret and all selection
/// ranges. Edits and selections use full-document positions. For `%` at an
/// empty main caret in an editable document, an invalid scope is an error.
pub fn close_percent_brace_in(
    state: &EditorState,
    scope: Range<usize>,
    typed: &str,
) -> Result<Option<Transaction>, EditError> {
    let main = state.selection().main().range();
    if typed != "%" || !main.is_empty() || state.read_only() {
        return Ok(None);
    }
    if !state.text().is_valid_range(scope.clone()) {
        return Err(EditError::InvalidRange);
    }
    let caret = main.start;
    if caret <= scope.start
        || caret >= scope.end
        || state.text().slice(caret - 1..caret + 1) != Some("{}")
        || state.selection().ranges().iter().any(|selection| {
            let range = selection.range();
            range.start < scope.start || range.end > scope.end
        })
    {
        return Ok(None);
    }

    percent_pair(state).map(Some)
}

pub(crate) fn plan_percent_brace_input(
    input: InputChange<'_>,
) -> Result<Option<Transaction>, EditError> {
    let state = input.state();
    let range = input.range();
    // The upstream handler gates on the host's reported range, but edits
    // the state's selections. The scoped direct-typing API keeps its guard.
    if state.read_only()
        || input.text() != "%"
        || !range.is_empty()
        || range.start == 0
        || range.end >= state.text().len()
        || state.text().slice(range.start - 1..range.end + 1) != Some("{}")
    {
        return Ok(None);
    }
    percent_pair(state).map(Some)
}

/// Install the lossless template handler for already-routed ordinary input.
/// The host checks whether input is allowed and excludes composition. The
/// reported input range must be an empty range between `{}`. The handler then
/// replaces all selected ranges with `%%`, even at other positions.
pub fn close_percent_brace_input_utf16() -> crate::utf16::Extension {
    static HANDLER: LazyLock<crate::utf16::Extension> = LazyLock::new(new_percent_handler);
    HANDLER.clone()
}

/// The Liquid `closePercentBrace` export has the same behavior as Jinja's
/// handler but is a distinct extension.
pub fn liquid_percent_brace_input_utf16() -> crate::utf16::Extension {
    static HANDLER: LazyLock<crate::utf16::Extension> = LazyLock::new(new_percent_handler);
    HANDLER.clone()
}

fn new_percent_handler() -> crate::utf16::Extension {
    use crate::utf16::{Change, ChangeSet, EditorSelection, RangeEdit};
    input_handler(|input| {
        let state = input.state();
        let range = input.range();
        const PERCENT: u16 = b'%' as u16;
        if !range.is_empty()
            || range.start == 0
            || range.end >= state.text().len()
            || input.text().len() != 1
            || input.text().slice_units(0..1, &[10])? != [PERCENT]
            || state
                .text()
                .slice_units(range.start - 1..range.end + 1, &[10])?
                != [b'{' as u16, b'}' as u16]
        {
            return Ok(InputHandling::Pass);
        }
        let text = state.to_text(&[PERCENT; 2])?;
        let mut plan = state
            .change_by_range(|selection| {
                let from = selection.from();
                Ok(RangeEdit {
                    changes: ChangeSet::of(
                        state.text().len(),
                        [Change::new(from..selection.to(), text.clone())],
                    )?,
                    selection: EditorSelection::cursor(from + 1, None, None, None),
                    effects: Vec::new(),
                })
            })?
            .into_plan();
        plan.annotations
            .push(Transaction::user_event_annotation().of("input.type".into()));
        plan.scroll_into_view = true;
        let prepared = state.prepare_transaction(&[plan.as_spec()])?;
        Ok(InputHandling::Propose(Box::new(prepared)))
    })
}

fn percent_pair(state: &EditorState) -> Result<Transaction, EditError> {
    let transaction = state.change_by_range(|selection| {
        let range = selection.range();
        let caret = range.start + 1;
        Ok(RangeEdit {
            changes: ChangeSet::single(Change::new(range, "%%"))?,
            selection: SelectionRange::new(caret, caret),
            effects: Vec::new(),
        })
    })?;
    Ok(transaction
        .with_user_event("input.type")
        .with_scroll_into_view())
}
