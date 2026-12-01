use codemirror_rs::{
    EditorState,
    language::{
        fold::foldable_in_state,
        markdown::{markdown, markdown_snapshot},
    },
    language_data::NativeSyntax,
};
use serde_json::{Value, json};

#[test]
fn pinned_html_structure_across_blank_quote_lines() {
    replay("nodes");
}

#[test]
fn pinned_html_folds_across_blank_quote_lines() {
    replay("folds");
}

fn replay(field: &str) {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/markdown_quoted_html_blank_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            markdown(Default::default()),
        )
        .unwrap();
        let actual = if field == "nodes" {
            let snapshot = markdown_snapshot(&state).unwrap();
            let NativeSyntax::Markdown(doc) = snapshot.syntax() else {
                panic!("expected Markdown syntax");
            };
            Value::Array(
                doc.nodes()
                    .map(|node| {
                        let range = node.range();
                        json!([node.kind().name(), range.start, range.end])
                    })
                    .collect(),
            )
        } else {
            let folds = (1..=state.text().line_count())
                .map(|number| {
                    let line = state.text().line(number).unwrap();
                    foldable_in_state(&state, line.range.start, line.range.end)
                        .map(|range| [range.start, range.end])
                })
                .collect::<Vec<_>>();
            json!(folds)
        };
        let expected = &row[field];
        if &actual != expected {
            mismatches.push(format!(
                "{}:\n  native {actual}\n  pinned {expected}",
                row["name"]
            ));
        }
    }
    assert!(mismatches.is_empty(), "{field}:\n{}", mismatches.join("\n"));
}
