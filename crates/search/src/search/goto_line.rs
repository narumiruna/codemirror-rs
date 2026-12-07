use crate::{
    EditorSelection, EditorState, Text, Transaction,
    line_projection::command_line_projection,
    view::{SCROLL_INTO_VIEW, ScrollStrategy, ScrollTarget},
};

use crate::view::panels::{
    DialogConfig, DialogContent, DialogFocus, DialogId, DialogInput, DialogSubmission, get_dialog,
    show_dialog,
};

/// Native work for the Go to Line shortcut. Only focus controls after the
/// opening transaction has been accepted.
pub enum OpenGotoLine {
    SelectInput(DialogId),
    Open(GotoLineDialog, Transaction),
}

/// Retains the original document and selection for relative submissions.
pub struct GotoLineDialog {
    id: DialogId,
    opening: EditorState,
}

impl GotoLineDialog {
    pub fn id(&self) -> DialogId {
        self.id
    }

    /// Finish the same opening once. Escape and invalid input do not navigate.
    /// Use the opening state's logical offset in the current document. If the
    /// offset no longer exists, close without changing the selection.
    pub fn finish(&self, current: &EditorState, value: Option<&str>) -> Option<Transaction> {
        if get_dialog(current, "cm-goto-line")?.id() != self.id {
            return None;
        }
        let Some(value) = value else {
            return Some(Transaction::default().with_effects([self.id.close()]));
        };
        let navigation = goto_line_between(&self.opening, current, value).unwrap_or_default();
        Some(navigation.with_effects([self.id.submit(DialogSubmission {
            form: None,
            fields: vec![("line".into(), value.to_owned())],
        })]))
    }
}

/// Describe the stock bottom prompt, or select the existing field without
/// resetting its draft. The host owns the field and restores editor focus.
pub fn open_goto_line(state: &EditorState) -> OpenGotoLine {
    if let Some(dialog) = get_dialog(state, "cm-goto-line") {
        return OpenGotoLine::SelectInput(dialog.id());
    }
    let projected = command_line_projection(state);
    let text = projected.as_ref().unwrap_or_else(|| state.text());
    let line = text
        .line_at(state.selection().main().head())
        .expect("valid selection");
    let request = show_dialog(
        state,
        DialogConfig {
            classes: vec!["cm-goto-line".into()],
            focus: DialogFocus::First,
            content: DialogContent::Prompt {
                label: state.phrase("Go to line", &[]),
                input: Some(DialogInput {
                    name: "line".into(),
                    value: line.number.to_string(),
                    ..Default::default()
                }),
                submit_label: state.phrase("go", &[]),
            },
            ..Default::default()
        },
    );
    OpenGotoLine::Open(
        GotoLineDialog {
            id: request.id,
            opening: state.clone(),
        },
        request.transaction,
    )
}

/// Resolve `@codemirror/search` 6.7.3 `gotoLine` input to a UTF-8 byte position.
///
/// Pass the document and main selection head from when the dialog opened.
/// The input has an optional sign, line number, `:` followed by a column, and
/// `%`, in that order. Numbers use ASCII digits. Do not include whitespace.
/// An omitted line number uses the origin line, even with a sign or `%`.
/// Lines are one-based. A signed line number is relative to the origin line.
/// Percentages use the document's line count and round to the nearest line.
///
/// An omitted column is zero. Columns count UTF-16 code units, not graphemes
/// or display cells. A column inside a surrogate pair maps to the start of
/// that scalar.
/// Lines and columns clip to the bounds of [`Text`], which preserves CRLF
/// bytes and treats a lone CR as content.
///
/// Return `None` for invalid input or an invalid head. The host can use the
/// result to set a single cursor and center it. No dialog or editor state is
/// changed here.
pub fn goto_line(text: &Text, head: usize, input: &str) -> Option<usize> {
    let origin = text.line_at(head)?.number;
    let (number, column) = target_line(input, origin, text.line_count())?;
    let line = text.line(number)?;
    Some(line.range.start + column_bytes(line.text, column))
}

fn column_bytes(text: &str, mut remaining: usize) -> usize {
    let mut position = 0;
    for scalar in text.chars() {
        let Some(next) = remaining.checked_sub(scalar.len_utf16()) else {
            break;
        };
        remaining = next;
        position += scalar.len_utf8();
    }
    position
}

pub(super) fn target_line(input: &str, origin: usize, lines: usize) -> Option<(usize, usize)> {
    let (sign, input) = match input.as_bytes().first().copied() {
        sign @ Some(b'+' | b'-') => (sign, &input[1..]),
        _ => (None, input),
    };
    let percent = input.strip_suffix('%');
    let input = percent.unwrap_or(input);
    let (line, column) = match input.split_once(':') {
        Some((line, column)) => (line, decimal(column)? as usize),
        None => (input, 0),
    };

    let number = if line.is_empty() {
        origin
    } else {
        let magnitude = decimal(line)?;
        let signed = if sign == Some(b'-') {
            -magnitude
        } else {
            magnitude
        };
        let target = if percent.is_some() {
            // Keep the reference's floating-point operation order.
            let mut ratio = signed / 100.0;
            if sign.is_some() {
                ratio += origin as f64 / lines as f64;
            }
            // A negative tie may round differently from Math.round, but it
            // clips to line 1 in both cases.
            (lines as f64 * ratio).round()
        } else if sign.is_some() {
            signed + origin as f64
        } else {
            magnitude
        };
        (target as usize).clamp(1, lines)
    };

    Some((number, column))
}

/// Resolve a Go to line submission against the editor snapshot from when
/// the dialog opened. Use its configured editor line projection when present.
/// Set a single cursor and request vertical centering. For a mounted dialog,
/// [`GotoLineDialog::finish`] also checks the current document.
pub fn goto_line_transaction(opening: &EditorState, input: &str) -> Option<Transaction> {
    goto_line_between(opening, opening, input)
}

fn goto_line_between(
    opening: &EditorState,
    current: &EditorState,
    input: &str,
) -> Option<Transaction> {
    let head = opening.selection().main().head();
    let projected = command_line_projection(opening);
    let text = projected.as_ref().unwrap_or_else(|| opening.text());
    let current_projection = command_line_projection(current);
    let now = current_projection
        .as_ref()
        .unwrap_or_else(|| current.text());
    let position = if text.same_node(now) {
        goto_line(text, head, input)?
    } else {
        let origin = text.line_at(head)?.number;
        let (number, column) = target_line(input, origin, text.line_count())?;
        // The dialog dispatches an absolute unit offset, not a mapped change
        // position. Count one unit per logical break. Round split scalars only
        // in the receiving byte document, never in the opening document.
        let mut offset = column.min(text.line(number)?.text.encode_utf16().count());
        for i in 1..number {
            offset += text.line(i)?.text.encode_utf16().count() + 1;
        }
        (1..=now.line_count()).find_map(|i| {
            let line = now.line(i)?;
            let units = line.text.encode_utf16().count();
            if offset <= units {
                Some(line.range.start + column_bytes(line.text, offset))
            } else {
                offset -= units + 1;
                None
            }
        })?
    };
    let target = ScrollTarget {
        y: ScrollStrategy::Center,
        ..ScrollTarget::at(position)
    };
    Some(
        Transaction::default()
            .with_selection(EditorSelection::single(position, position))
            .with_effects([SCROLL_INTO_VIEW.of(target)]),
    )
}

fn decimal(input: &str) -> Option<f64> {
    if !input.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    // The reference parses with Number, including overflow to infinity.
    input.parse().ok()
}
