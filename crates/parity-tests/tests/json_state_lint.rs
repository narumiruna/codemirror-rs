use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR,
    language::json::{json_editor_linter, json_state_linter},
    lint::Severity,
};
use serde_json::{Value, json};

#[test]
fn json_state_lint_matches_pinned_logical_documents() {
    for line in include_str!("fixtures/json_state_lint.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let state = EditorState::create(
            row["source"].as_str().unwrap(),
            None,
            row["separator"]
                .as_str()
                .map_or_else(Extension::default, |separator| {
                    LINE_SEPARATOR.of(separator.to_owned())
                }),
        )
        .unwrap();
        assert_eq!(
            state.text().as_str(),
            row["native"].as_str().unwrap(),
            "{line}"
        );
        let diagnostics = json_state_linter(&state);
        let actual: Vec<_> = diagnostics
            .iter()
            .map(|d| {
                assert_eq!(d.severity, Severity::Error, "{line}");
                assert!(state.text().slice(d.range.clone()).is_some(), "{line}");
                json!([d.range.start, d.range.end, "error", d.message])
            })
            .collect();
        assert_eq!(json!(actual), row["diagnostics"], "{line}");
        if matches!(
            row["name"].as_str(),
            Some("literal CR adjacent to a configured break" | "literal CR in error context")
        ) {
            // Applying the default projection would turn literal CR into breaks.
            assert_ne!(
                json_editor_linter(state.text())[0].message,
                diagnostics[0].message,
                "{line}"
            );
        }
    }
}
