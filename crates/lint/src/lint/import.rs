use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    EditError, EditorState, StateEffectType, Text, Transaction, line_projection::EditorOffsets,
};

use super::{Action, Diagnostic, DiagnosticMessageRenderer, Severity, enable_lint};

/// A source diagnostic in CodeMirror UTF-16 code units.
/// Its actions use the current UTF-8 marker positions, not this range.
#[derive(Clone, Debug)]
pub struct Utf16Diagnostic {
    pub range: Range<usize>,
    pub severity: Severity,
    pub message: String,
    pub render_message: Option<DiagnosticMessageRenderer>,
    pub source: Option<String>,
    pub mark_class: Option<String>,
    pub actions: Vec<Action>,
}

impl Utf16Diagnostic {
    pub fn new(range: Range<usize>, severity: Severity, message: impl Into<String>) -> Self {
        Self {
            range,
            severity,
            message: message.into(),
            render_message: None,
            source: None,
            mark_class: None,
            actions: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct ImportedRange {
    pub(super) units: Range<usize>,
    pub(super) clipped_end: bool,
}

pub(super) struct Import {
    pub(super) text: Text,
    pub(super) diagnostics: Vec<Arc<Diagnostic>>,
}

pub(super) static IMPORT_DIAGNOSTICS: LazyLock<StateEffectType<Import>> =
    LazyLock::new(StateEffectType::new);

/// Replace whole-document diagnostics imported from CodeMirror, enabling lint
/// if necessary. Count each stored line break as one UTF-16 unit, including
/// a raw CRLF. CR and LF inside a stored line count as content units.
///
/// Clip only an end past EOF. A clipped mark includes insertions at its end;
/// a mark that ends exactly at EOF does not. A point stays before insertions.
/// [`Diagnostic::range`] holds the original checked byte range after clipping;
/// [`Diagnostic::source_utf16_range`] preserves the supplied unit range.
///
/// Return [`EditError::InvalidRange`] for the entire import if a range is
/// reversed, starts past EOF, or has an endpoint inside a surrogate pair.
/// Dispatch the transaction against the supplied text. Lint ignores the
/// import if the start text differs or the same transaction edits the document.
/// Native byte publications and scoped lint runs do not clip ranges.
pub fn import_utf16_diagnostics(
    state: &EditorState,
    diagnostics: Vec<Utf16Diagnostic>,
) -> Result<Transaction, EditError> {
    let text = state.text();
    let offsets = EditorOffsets::for_text(text);
    let eof = offsets.editor(text.len());
    let diagnostics = diagnostics
        .into_iter()
        .map(|diagnostic| {
            let range = diagnostic.range;
            if range.start > range.end || range.start > eof {
                return Err(EditError::InvalidRange);
            }
            let bytes = offsets.source(range.start)..offsets.source(range.end.min(eof));
            if !text.is_valid_range(bytes.clone()) {
                return Err(EditError::InvalidRange);
            }
            Ok(Arc::new(Diagnostic {
                range: bytes,
                severity: diagnostic.severity,
                message: diagnostic.message,
                render_message: diagnostic.render_message,
                source: diagnostic.source,
                mark_class: diagnostic.mark_class,
                actions: diagnostic.actions,
                imported: Some(ImportedRange {
                    clipped_end: range.end > eof,
                    units: range,
                }),
            }))
        })
        .collect::<Result<_, _>>()?;
    Ok(enable_lint(
        state,
        Transaction::default().with_effects([IMPORT_DIAGNOSTICS.of(Import {
            text: text.clone(),
            diagnostics,
        })]),
    ))
}
