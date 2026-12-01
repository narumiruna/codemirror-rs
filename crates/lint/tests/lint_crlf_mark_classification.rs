//! Replay `fixtures/lint_crlf_mark_classification.mjs` with the pinned Chromium runner.

use codemirror_lint::{
    Diagnostic, Severity, extension, lint_diagnostic_decorations, set_diagnostics,
};
use codemirror_state::{EditorState, Extension, LINE_SEPARATOR};
use codemirror_view::view::decorations::DecorationKind;

#[test]
fn only_configured_line_breaks_turn_short_diagnostics_into_points() {
    let expected: Vec<_> = include_str!("fixtures/lint_crlf_mark_classification.tsv")
        .lines()
        .collect();
    let actual: Vec<_> = expected
        .iter()
        .map(|row| {
            let (policy, rest) = row.split_once('\t').unwrap();
            let (label, _) = rest.split_once('\t').unwrap();
            let separator = match policy {
                "default" => Extension::default(),
                "lf" => LINE_SEPARATOR.of("\n".into()),
                "crlf" => LINE_SEPARATOR.of("\r\n".into()),
                "cr" => LINE_SEPARATOR.of("\r".into()),
                _ => panic!("unknown line separator: {policy}"),
            };
            let breaks = match label {
                "CR" => "\r",
                "LF" => "\n",
                "CRLF" => "\r\n",
                "CRLF+LF" => "\r\n\n",
                "LF+CRLF" => "\n\r\n",
                "LF+CR" => "\n\r",
                _ => panic!("unknown line breaks: {label}"),
            };
            let prefix = "😀x";
            let source = format!("{prefix}{breaks}y");
            let from = prefix.len();
            let to = from + breaks.len();
            let mut state =
                EditorState::with_extensions(source, Extension::group([extension(), separator]))
                    .unwrap();
            state
                .update(set_diagnostics(vec![Diagnostic::new(
                    from..to,
                    Severity::Warning,
                    "breaks",
                )]))
                .unwrap();
            let decorations = lint_diagnostic_decorations(&state);
            let marks = decorations.iter(0).map(|mark| {
                let kind = match mark.value.kind() {
                    DecorationKind::Mark(_) => "mark",
                    DecorationKind::Widget { .. } => "point",
                    other => panic!("unexpected decoration: {other:?}"),
                };
                format!("{kind}:{}..{}", mark.from, mark.to)
            });
            std::iter::once(format!("{policy}\t{label}"))
                .chain(marks)
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect();
    assert_eq!(actual, expected);
}
