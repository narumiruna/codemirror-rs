use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    lint::{Diagnostic, Severity, lint_gutter, lint_gutter_markers, set_diagnostics_for},
};
use serde_json::{Value, json};

fn check(state: &mut EditorState, expected: &Value, name: &Value) {
    assert_eq!(state.text().as_str(), expected["source"], "{name}");
    let diagnostics: Vec<(usize, String)> =
        serde_json::from_value(expected["diagnostics"].clone()).unwrap();
    let publication = set_diagnostics_for(
        state,
        diagnostics
            .into_iter()
            .map(|(at, message)| Diagnostic::new(at..at, Severity::Warning, message))
            .collect(),
    );
    state.update(publication).unwrap();
    let actual: Vec<_> = lint_gutter_markers(state)
        .unwrap()
        .iter(0)
        .map(|marker| {
            let messages: Vec<_> = marker
                .value
                .diagnostics()
                .iter()
                .map(|diagnostic| &diagnostic.message)
                .collect();
            json!([marker.from, messages])
        })
        .collect();
    assert_eq!(json!(actual), expected["markers"], "{name}");
}

#[test]
fn lint_groups_diagnostics_by_stored_lines_before_and_after_an_edit() {
    for row in include_str!("fixtures/lint_explicit_text_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let separator = row["separator"].as_str().unwrap();
        let extension = Extension::group([
            LINE_SEPARATOR.of(separator.into()),
            lint_gutter(Default::default()),
        ]);
        let replay = |mut state: EditorState| {
            check(&mut state, &row["before"], &row["name"]);
            let (at, insert): (usize, String) =
                serde_json::from_value(row["edit"].clone()).unwrap();
            let changes = state.changes([(at..at, insert)]).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            check(&mut state, &row["after"], &row["name"]);
        };
        replay(
            EditorState::create_from_text(Text::from_lines(&lines), None, extension.clone())
                .unwrap(),
        );
        if matches!(separator, "\r\n" | "||") {
            replay(EditorState::create(lines.join(separator), None, extension).unwrap());
        }
    }
}
