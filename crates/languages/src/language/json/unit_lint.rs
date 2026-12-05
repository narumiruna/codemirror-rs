use std::{future::ready, sync::Arc};

use crate::{
    EditError, EditorState as ByteEditorState,
    line_projection::{NormalizedInput, logical_editor_line_view},
    lint::{
        Severity,
        utf16::{
            LintDocument, PointDiagnostic,
            batch::{Diagnostic, providers::LintSource},
        },
    },
    utf16::{EditorState, TransactionPlan},
};

use super::{JsonUnitDiagnostic, json_parse_linter_utf16, linter};

/// Run the lossless JSON linter on a byte editor's logical document.
///
/// The result's position and message count UTF-16 units, not original bytes.
/// It can contain a position inside a surrogate pair or a lone surrogate in
/// an error excerpt. Use [`super::json_state_linter`] for checked byte ranges.
pub fn json_pinned_state_linter(
    state: &ByteEditorState,
) -> Result<Option<JsonUnitDiagnostic>, EditError> {
    let input = NormalizedInput::for_state(state);
    let source: Vec<_> = input.text.encode_utf16().collect();
    linter::unit_diagnostic_with_lines(&source, |number| {
        let projected = logical_editor_line_view(&state.context())?;
        let lines = projected.as_ref().unwrap_or(state.text());
        let line = lines.line(number).ok_or(EditError::InvalidRange)?;
        let start = input.normalized_byte(line.range.start);
        Ok(input.text[..start].encode_utf16().count())
    })
}

/// Make the stock JSON parse linter for the lossless batch scheduler.
/// It reads the whole document with LF for stored breaks, independent of the
/// active parser, viewport, or output separator. It emits at most one error
/// point. A source failure or a negative point fails the run without clearing
/// the previous markers. The caller drives the timer and adopts the result.
pub fn json_parse_lint_source_utf16() -> LintSource {
    LintSource::asynchronous(|state| {
        ready(batch_diagnostics(state).map_err(|error| format!("JSON linter: {error:?}")))
    })
}

fn batch_diagnostics(state: &EditorState) -> Result<Vec<Arc<Diagnostic>>, EditError> {
    let Some(point) = json_parse_linter_utf16(state.text())? else {
        return Ok(Vec::new());
    };
    let pos = usize::try_from(point.position).map_err(|_| EditError::InvalidRange)?;
    Ok(vec![Arc::new(Diagnostic::new(
        pos..pos,
        Severity::Error,
        point.message,
    ))])
}

/// Scan the whole lossless JSON document and plan to replace or clear its lint
/// point. Install [`crate::lint::utf16::extension`] explicitly. Without it,
/// this returns `Ok(None)` without scanning. This does not use syntax or a viewport.
///
/// Source errors and invalid point positions return an error, not a clear.
/// A plan only publishes against the scanned revision and must be applied and
/// adopted by the caller. Use [`json_parse_linter_utf16`] for the raw signed
/// position, including positions that cannot be published.
pub fn json_lint_publication_utf16(
    state: &EditorState,
) -> Result<Option<TransactionPlan>, EditError> {
    let Some(document) = LintDocument::capture(state)? else {
        return Ok(None);
    };
    let result = json_parse_linter_utf16(document.text())?.map(|row| PointDiagnostic {
        position: row.position,
        severity: Severity::Error,
        message: row.message,
    });
    document.publication_plan(state, result)
}
