use codemirror_rs::{
    EditorState, Extension, LINE_SEPARATOR,
    language::json::{JsonParseJob, json_editor_linter, json_state_linter},
    language_data::{NativeSyntax, attached_language_snapshot, json_language},
    lint::Severity,
};
use serde_json::{Value, json};

#[test]
fn json_state_parsing_and_lint_match_pinned_logical_documents() {
    for line in include_str!("fixtures/json_state_lint.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let state = EditorState::create(
            row["source"].as_str().unwrap(),
            None,
            Extension::group([
                json_language().extension(),
                row["separator"]
                    .as_str()
                    .map_or_else(Extension::default, |separator| {
                        LINE_SEPARATOR.of(separator.to_owned())
                    }),
            ]),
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
        let attached = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Json(document) = attached.syntax() else {
            panic!("expected a JSON snapshot");
        };
        let nodes = document
            .nodes()
            .map(|node| {
                let range = node.range();
                json!([node.kind().name(), range.start, range.end])
            })
            .collect::<Vec<_>>();
        assert_eq!(json!(nodes), row["tree"], "{line}: attached");

        let mut job = JsonParseJob::new(state.text().clone());
        let output = job
            .advance(state.text().len(), 4096)
            .unwrap()
            .output
            .unwrap();
        assert!(output.complete, "{line}: viewport");
        let mut nodes = Vec::new();
        let mut pending = vec![output.tree.root()];
        while let Some(node) = pending.pop() {
            let range = node.range();
            nodes.push(json!([node.name(), range.start, range.end]));
            pending.extend(node.children().rev());
        }
        assert_eq!(json!(nodes), row["tree"], "{line}: viewport");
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
