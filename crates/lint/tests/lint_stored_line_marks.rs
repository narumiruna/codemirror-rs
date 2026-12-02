//! Replay Chromium with SHA-512-verified Lint 6.9.8, State 6.7.6, and View 6.44.0.
//! Run from the repository root to recapture UTF-8 positions:
//! `node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archives> <chrome> @codemirror/lint crates/lint/tests/fixtures/lint_stored_line_marks.mjs`

use codemirror_lint::{
    Diagnostic, Severity, for_each_diagnostic, lint_diagnostic_decorations, next_diagnostic,
    previous_diagnostic, set_diagnostics_for,
};
use codemirror_state::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
};
use codemirror_view::view::decorations::DecorationKind;

fn navigate(
    state: &mut EditorState,
    command: fn(&EditorState) -> Option<Transaction>,
    start: usize,
) -> String {
    state
        .update(Transaction::default().with_selection(EditorSelection::single(start, start)))
        .unwrap();
    let Some(transaction) = command(state) else {
        return "-".into();
    };
    assert!(transaction.scroll_into_view());
    state.update(transaction).unwrap();
    let selection = state.selection().main();
    format!("{}..{}", selection.anchor(), selection.head())
}

#[test]
fn lint_marks_and_navigation_use_stored_line_breaks() {
    let mut mismatches = Vec::new();
    for row in include_str!("fixtures/lint_stored_line_marks.tsv").lines() {
        let [
            label,
            mode,
            policy,
            input,
            range,
            marks,
            mapped,
            next,
            previous,
        ]: [&str; 9] = row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let lines: Vec<_> = input
            .split(';')
            .map(|line| line.replace("\\r", "\r").replace("\\n", "\n"))
            .collect();
        let extensions = match policy {
            "default" => Extension::default(),
            "cr" => LINE_SEPARATOR.of("\r".into()),
            "crlf" => LINE_SEPARATOR.of("\r\n".into()),
            "custom" => LINE_SEPARATOR.of("||".into()),
            _ => panic!("unknown separator {policy}"),
        };
        let mut state = match mode {
            "stored" => {
                let lines: Vec<_> = lines.iter().map(String::as_str).collect();
                EditorState::create_from_text(Text::from_lines(&lines), None, extensions)
            }
            "parsed" => EditorState::create(&lines[0], None, extensions),
            _ => panic!("unknown construction mode {mode}"),
        }
        .unwrap();
        let (from, to) = range.split_once("..").unwrap();
        let range = from.parse().unwrap()..to.parse().unwrap();
        let publication = set_diagnostics_for(
            &state,
            vec![Diagnostic::new(
                range.clone(),
                Severity::Warning,
                "diagnostic",
            )],
        );
        state.update(publication).unwrap();

        let decorations = lint_diagnostic_decorations(&state);
        let actual_marks = decorations
            .iter(0)
            .map(|mark| {
                let kind = match mark.value.kind() {
                    DecorationKind::Mark(_) => "mark",
                    DecorationKind::Widget { .. } => "point",
                    other => panic!("unexpected lint decoration: {other:?}"),
                };
                format!("{kind}:{}..{}", mark.from, mark.to)
            })
            .collect::<Vec<_>>()
            .join(",");
        let mut actual_ranges = Vec::new();
        for_each_diagnostic(&state, |entry| {
            assert_eq!(entry.diagnostic.range, range, "original range: {label}");
            actual_ranges.push(format!("{}..{}", entry.range.start, entry.range.end));
        });
        let end = state.text().len();
        let actual = [
            actual_marks,
            actual_ranges.join(","),
            navigate(&mut state, next_diagnostic, 0),
            navigate(&mut state, previous_diagnostic, end),
        ];
        let expected = [marks, mapped, next, previous];
        if actual != expected {
            mismatches.push(format!("{label}: got {actual:?}, expected {expected:?}"));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
