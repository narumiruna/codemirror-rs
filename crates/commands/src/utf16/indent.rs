use std::collections::BTreeMap;

use codemirror_language::utf16::{
    IndentContext, IndentOptions, get_indentation_with, syntax_indentation, whitespace_prefix,
};
use codemirror_state::{
    Assoc, EditError, MapMode,
    utf16::{
        Change, ChangeSet, EditorState, RangeEdit, SelectionEdit, SelectionRange, Text, TextInput,
        TransactionPlan, count_column,
    },
};

use super::plan_with_selection;
use crate::Indentation;

/// Insert one indentation unit on each touched stored line. A nonempty
/// selection ending at the start of the next line does not include that line.
/// The host supplies the indentation policy. Return `None` when read-only.
/// The plan carries `input.indent` and does not request reveal.
pub fn indent_more(
    state: &EditorState,
    indent: Indentation,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let units: Vec<_> = indent.at_column(indent.width()).encode_utf16().collect();
    let text = state.to_text(&units)?;
    let edit = change_selected_lines(state, |start, _, _| {
        Ok(Some(Change::new(start..start, text.clone())))
    })?;
    Ok(Some(plan_with_selection(
        edit.changes,
        edit.selection,
        "input.indent",
        false,
    )))
}

/// Dedent each touched stored line by one supplied indentation unit. Keep
/// the longest common prefix of the existing whitespace and the target
/// indent. Return `None` when read-only. The plan carries `delete.dedent`
/// and does not request reveal, even if the selected lines have no indent.
pub fn indent_less(
    state: &EditorState,
    indent: Indentation,
) -> Result<Option<TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let edit = change_selected_lines(state, |start, line, _| {
        let space: Vec<_> = line.iter_units(0..whitespace_prefix(line))?.collect();
        if space.is_empty() {
            return Ok(None);
        }
        let col = count_column(&space, indent.tab_size, space.len()).saturating_sub(indent.width());
        let insert: Vec<_> = indent.at_column(col).encode_utf16().collect();
        let keep = space
            .iter()
            .zip(&insert)
            .take_while(|(a, b)| a == b)
            .count();
        Ok(Some(Change::new(
            start + keep..start + space.len(),
            state.to_text(&insert[keep..])?,
        )))
    })?;
    Ok(Some(plan_with_selection(
        edit.changes,
        edit.selection,
        "delete.dedent",
        false,
    )))
}

/// Indent selected lines if any selection is nonempty. Otherwise insert a
/// tab at each caret, using the state's line separator. Like CodeMirror,
/// the caret-only path does not check read-only; check edit permission in
/// the caller. That path requests reveal and carries `input`.
pub fn insert_tab(
    state: &EditorState,
    indent: Indentation,
) -> Result<Option<TransactionPlan>, EditError> {
    if state
        .selection()
        .ranges()
        .iter()
        .any(|range| !range.is_empty())
    {
        return indent_more(state, indent);
    }
    let edit = state.replace_selection(TextInput::Units(&[u16::from(b'\t')]))?;
    Ok(Some(plan_with_selection(
        edit.changes,
        edit.selection,
        "input",
        true,
    )))
}

/// Whether the syntax indentation command handled the selection and produced an edit.
#[derive(Debug)]
pub enum IndentSelection {
    /// No action in a read-only state.
    ReadOnly,
    /// The command handled the selection, but there are no changes to dispatch.
    Unchanged,
    /// Apply the plan with the `indent` user event and no reveal request.
    Changed(TransactionPlan),
}

/// Normalize selected stored lines with configured indentation services.
/// Later queries can read indentation planned for earlier lines. A nonempty
/// selection ending at a line start does not select that line. Keep an
/// identical replacement if the selection starts inside that indentation.
pub fn indent_selection(state: &EditorState) -> Result<IndentSelection, EditError> {
    indent_selection_with(state, syntax_indentation)
}

/// Like [`indent_selection`], with a host syntax rule when services defer.
pub fn indent_selection_with(
    state: &EditorState,
    mut syntax: impl FnMut(&IndentContext<'_>, usize) -> Option<usize>,
) -> Result<IndentSelection, EditError> {
    if state.read_only() {
        return Ok(IndentSelection::ReadOnly);
    }
    let mut updated = BTreeMap::new();
    let edit = change_selected_lines(state, |start, line, range| {
        let lookup = |start| updated.get(&start).copied();
        let context = IndentContext::new(
            state,
            IndentOptions {
                override_indentation: Some(&lookup),
                ..IndentOptions::default()
            },
        )?;
        let Some(col) = get_indentation_with(&context, start, &mut syntax)? else {
            return Ok(None);
        };
        let prefix = whitespace_prefix(line);
        let col = if prefix == line.len() { 0 } else { col };
        let desired = context.indent_string(col);
        if range.from() < start + prefix || !line.iter_units(0..prefix)?.eq(desired.iter().copied())
        {
            updated.insert(start, col);
            Ok(Some(Change::new(
                start..start + prefix,
                state.to_text(&desired)?,
            )))
        } else {
            Ok(None)
        }
    })?;
    Ok(if edit.changes.is_empty() {
        IndentSelection::Unchanged
    } else {
        IndentSelection::Changed(plan_with_selection(
            edit.changes,
            edit.selection,
            "indent",
            false,
        ))
    })
}

fn change_selected_lines(
    state: &EditorState,
    mut edit_line: impl FnMut(usize, &Text, SelectionRange) -> Result<Option<Change>, EditError>,
) -> Result<SelectionEdit, EditError> {
    let text = state.text();
    let mut next = 0;
    state.change_by_range(|selection| {
        let mut pos = selection.from().max(next);
        let mut changes = Vec::new();
        while pos <= selection.to() {
            let line = text.line_at(pos).ok_or(EditError::InvalidSelection)?;
            let start = line.range.start;
            if start >= next && (selection.is_empty() || start < selection.to()) {
                changes.extend(edit_line(start, &line.text, selection)?);
                next = line.range.end + 1;
            }
            pos = line.range.end + 1;
        }
        let changes = ChangeSet::of(text.len(), changes)?;
        let map = |at| {
            changes
                .desc()
                .map_pos(at, Assoc::After, MapMode::Simple)
                .ok_or(EditError::InvalidSelection)
        };
        let selection = SelectionRange::new(map(selection.anchor())?, map(selection.head())?);
        Ok(RangeEdit {
            changes,
            selection,
            effects: Vec::new(),
        })
    })
}
