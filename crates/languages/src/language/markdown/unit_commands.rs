use crate::{
    Assoc, EditError, Transaction,
    language::utf16::{INDENT_UNIT, IndentStyle},
    utf16,
};

use super::{
    MarkdownMarkupCommand, MarkdownNewlineConfig, MarkdownUnitSyntax,
    commands::{MarkupCaret, MarkupPlan},
    markdown_syntax_utf16,
};

/// Plan Enter using the active, unmounted CommonMark UTF-16 snapshot.
/// This does not install a key binding, dispatch, or run transaction hooks.
/// Pass the result's `as_spec()` to `EditorState::prepare_transaction` to run hooks.
pub fn insert_newline_continue_markup_utf16(
    state: &utf16::EditorState,
) -> Result<Option<utf16::TransactionPlan>, EditError> {
    insert_newline_continue_markup_command_utf16(MarkdownNewlineConfig::default())(state)
}

/// Build a headless Enter planner with the given loose-list policy.
/// Return no plan in read-only states or if any range cannot continue markup.
pub fn insert_newline_continue_markup_command_utf16(
    config: MarkdownNewlineConfig,
) -> impl Fn(&utf16::EditorState) -> Result<Option<utf16::TransactionPlan>, EditError> {
    move |state| {
        plan_markup(
            state,
            MarkdownMarkupCommand::Continue,
            config.non_tight_lists,
        )
    }
}

impl MarkdownMarkupCommand {
    /// Plan a stock binding using the current lossless syntax, without dispatch.
    pub fn plan_utf16(
        self,
        state: &utf16::EditorState,
    ) -> Result<Option<utf16::TransactionPlan>, EditError> {
        plan_markup(
            state,
            self,
            MarkdownNewlineConfig::default().non_tight_lists,
        )
    }
}

/// Plan Backspace using the same snapshot and all-or-nothing rules as Enter.
pub fn delete_markup_backward_utf16(
    state: &utf16::EditorState,
) -> Result<Option<utf16::TransactionPlan>, EditError> {
    plan_markup(state, MarkdownMarkupCommand::DeleteBackward, true)
}

fn plan_markup(
    state: &utf16::EditorState,
    command: MarkdownMarkupCommand,
    non_tight_lists: bool,
) -> Result<Option<utf16::TransactionPlan>, EditError> {
    if state.read_only() {
        return Ok(None);
    }
    let Some(syntax) = markdown_syntax_utf16(state)? else {
        return Ok(None);
    };
    let Some(markup) = syntax.markup_syntax() else {
        return Ok(None);
    };
    let tabs = *state.facet(&INDENT_UNIT)? == IndentStyle::parse("\t")?;
    let mut edits = Vec::new();
    for range in state.selection().ranges() {
        let head = range.head();
        if !range.is_empty() {
            return Ok(None);
        }
        let Some(byte) = syntax.shadow_byte_at(head) else {
            return Ok(None);
        };
        let edit = match command {
            MarkdownMarkupCommand::Continue => markup.continue_markup(byte, non_tight_lists, tabs),
            MarkdownMarkupCommand::DeleteBackward => markup.delete_markup_backward(byte, tabs),
        };
        let Some(edit) = edit else {
            return Ok(None);
        };
        let Some(edit) = unit_edit(state, &syntax, *range, edit)? else {
            return Ok(None);
        };
        edits.push(edit);
    }
    let mut edits = edits.into_iter();
    let edit = state.change_by_range(|_| Ok(edits.next().expect("one edit per caret")))?;
    let mut plan = edit.into_plan();
    plan.scroll_into_view = true;
    let event = match command {
        MarkdownMarkupCommand::Continue => "input",
        MarkdownMarkupCommand::DeleteBackward => "delete",
    };
    plan.annotations
        .push(Transaction::user_event_annotation().of(event.into()));
    Ok(Some(plan))
}

fn unit_edit(
    state: &utf16::EditorState,
    syntax: &MarkdownUnitSyntax,
    original: utf16::SelectionRange,
    edit: MarkupPlan,
) -> Result<Option<utf16::RangeEdit>, EditError> {
    let mut changes = Vec::new();
    for (range, insert) in edit.changes.changes() {
        let Some((from, to)) = syntax
            .unit_at_shadow_byte(range.start)
            .zip(syntax.unit_at_shadow_byte(range.end))
        else {
            return Ok(None);
        };
        let Some(lines) = generated_lines(insert) else {
            return Ok(None);
        };
        // Use only synthesized markup and the configured separator as input.
        // Never serialize or reinterpret any part of the stored source lines.
        let mut units = Vec::new();
        for (i, line) in lines.enumerate() {
            if i != 0 {
                units.extend_from_slice(state.line_break());
            }
            units.extend(line.bytes().map(u16::from));
        }
        let insert = state.to_text(&units)?;
        changes.push(utf16::Change::new(from..to, insert));
    }
    let changes = utf16::ChangeSet::of(state.text().len(), changes)?;
    let selection = match edit.caret {
        MarkupCaret::Map(_) => original.map(changes.desc(), Assoc::Before)?,
        MarkupCaret::Offset {
            at,
            add,
            wide_break,
        } => {
            let Some(at) = syntax.unit_at_shadow_byte(at) else {
                return Ok(None);
            };
            let extra = if wide_break {
                state.line_break().len() - 1
            } else {
                0
            };
            let cursor = at
                .checked_add(add)
                .and_then(|n| n.checked_add(extra))
                .ok_or(EditError::LengthOverflow)?;
            if cursor > changes.new_length() {
                return Ok(None);
            }
            utf16::EditorSelection::cursor(cursor, None, None, None)
        }
    };
    Ok(Some(utf16::RangeEdit {
        changes,
        selection,
        effects: Vec::new(),
    }))
}

// A byte plan may take ASCII marker captures from the shadow. Only allow
// generated markup; in particular no surrogate placeholders or content CR.
fn generated_lines(insert: &str) -> Option<impl Iterator<Item = &str>> {
    insert
        .bytes()
        .all(|b| {
            matches!(
                b,
                b' ' | b'\t' | b'\n' | b'>' | b'0'
                    ..=b'9' | b'.' | b')' | b'-' | b'+' | b'*' | b'[' | b']'
            )
        })
        .then(|| insert.split('\n'))
}
