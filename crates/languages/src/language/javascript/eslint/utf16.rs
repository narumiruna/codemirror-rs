use std::{ops::Range, sync::Arc};

use codemirror_lint::lint::{
    Severity,
    utf16::batch::{Action, Diagnostic, providers::LintSource},
};
use serde_json::Value;

use crate::{
    EditError,
    language::javascript::{JavascriptOptions, javascript_language},
    utf16::{Change, ChangeSet, EditorState, Text, TransactionPlan},
};

/// Coordinates are one-based lines and UTF-16 columns. Message units are exact.
#[derive(Clone, Debug)]
pub struct EslintUnitFinding {
    pub line: usize,
    pub column: usize,
    pub end_line: Option<usize>,
    pub end_column: Option<usize>,
    pub severity: u8,
    pub message: Vec<u16>,
    pub rule_id: Option<Vec<u16>>,
    pub fix: Option<EslintUnitFix>,
}

/// A replacement in UTF-16 units relative to the start of the verifier region.
#[derive(Clone, Debug)]
pub struct EslintUnitFix {
    pub range: Range<usize>,
    pub text: Vec<u16>,
}

/// Adapt a trusted verifier to lossless lint. It receives each active direct
/// JavaScript-family region or stock HTML script/event region through
/// `slice_doc`, including configured separators and lone surrogates. This does
/// not start ESLint or evaluate text. Without a configuration, use the stock
/// defaults and call `recommended_rules` once. Ignore invalid finding ranges.
/// Fixes follow their current marker only while the captured text and language
/// still match. The host owns scheduling, rendering, and other input policy.
pub fn es_lint_utf16(
    verify: impl Fn(&[u16], &Value) -> Vec<EslintUnitFinding> + Send + Sync + 'static,
    config: Option<Value>,
    recommended_rules: impl FnOnce() -> Vec<String>,
) -> LintSource {
    let config = config.unwrap_or_else(|| super::default_config(recommended_rules()));
    LintSource::new(move |state| {
        let mut diagnostics = Vec::new();
        for region in regions(state) {
            let Ok(input) = state.slice_doc(region.clone()) else {
                continue;
            };
            diagnostics.extend(
                verify(&input, &config)
                    .into_iter()
                    .filter_map(|finding| diagnostic(state.text(), &region, finding).map(Arc::new)),
            );
        }
        diagnostics
    })
}

fn regions(state: &EditorState) -> Vec<Range<usize>> {
    javascript_language(JavascriptOptions::default())
        .find_regions_utf16(state)
        .unwrap_or_default()
}

fn diagnostic(
    text: &Text,
    region: &Range<usize>,
    finding: EslintUnitFinding,
) -> Option<Diagnostic> {
    let first = text.line_at(region.start)?;
    let translate = |line: usize, column: usize| {
        let offset = column.checked_sub(1)?;
        let prefix = if line == 1 {
            region.start - first.range.start
        } else {
            0
        };
        let line = text.line(first.number.checked_add(line.checked_sub(1)?)?)?;
        line.range.start.checked_add(prefix)?.checked_add(offset)
    };
    let start = translate(finding.line, finding.column)?;
    let end = match (finding.end_line, finding.end_column) {
        (None, _) | (_, Some(1)) => start,
        (Some(line), Some(column)) => translate(line, column)?,
        (Some(_), None) => return None,
    };
    if start < region.start || start > end || end > region.end {
        return None;
    }
    let severity = if finding.severity == 1 {
        Severity::Warning
    } else {
        Severity::Error
    };
    let mut diagnostic = Diagnostic::new(start..end, severity, finding.message);
    let mut source: Vec<_> = "eslint".encode_utf16().collect();
    if let Some(rule) = finding.rule_id.filter(|rule| !rule.is_empty()) {
        source.push(b':' as u16);
        source.extend(rule);
    }
    diagnostic.source = Some(source);
    if let Some(fix) = finding.fix
        && let Some(action) = fix_action(text, region, &diagnostic.range, fix)
    {
        diagnostic.actions.push(action);
    }
    Some(diagnostic)
}

fn fix_action(
    text: &Text,
    scope: &Range<usize>,
    diagnostic: &Range<usize>,
    fix: EslintUnitFix,
) -> Option<Action> {
    let from = scope.start.checked_add(fix.range.start)?;
    let to = scope.start.checked_add(fix.range.end)?;
    if from > to || to > scope.end {
        return None;
    }
    let mut guard = diagnostic.start.min(from)..diagnostic.end.max(to);
    if guard.is_empty() {
        guard.start = guard.start.saturating_sub(1).max(scope.start);
        guard.end = guard.end.saturating_add(1).min(scope.end);
    }
    let anchor = diagnostic.start - guard.start;
    let replace = from - guard.start..to - guard.start;
    let expected = text.slice(guard).ok()?;
    Some(Action::new(
        "fix".encode_utf16().collect(),
        move |state, current| {
            let invalid = EditError::InvalidRange;
            let start = current.start.checked_sub(anchor).ok_or(invalid)?;
            let end = start.checked_add(expected.len()).ok_or(invalid)?;
            if state.read_only()
                || current.end < current.start
                || current.end > end
                || state.text().slice(start..end).ok().as_ref() != Some(&expected)
                || !regions(state)
                    .into_iter()
                    .any(|region| region.start <= start && end <= region.end)
            {
                return Err(invalid);
            }
            let changes = ChangeSet::of(
                state.text().len(),
                [Change::new(
                    start + replace.start..start + replace.end,
                    state.to_text(&fix.text)?,
                )],
            )?;
            let mut plan = TransactionPlan::new(changes);
            plan.scroll_into_view = true;
            Ok(plan)
        },
    ))
}
