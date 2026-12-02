use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, SelectionRange,
    Transaction,
    language::markdown::{MarkdownConfig, delete_markup_backward, markdown},
};
use serde_json::{Value, json};

#[test]
fn markdown_backspace_on_continuation_lines_matches_the_pinned_command() {
    let mut rows = include_str!("fixtures/markdown_backspace_continuation.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let captured = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/lang-markdown")
        .unwrap();
    for key in ["name", "version", "integrity", "commit"] {
        assert_eq!(captured[key], pin[key]);
    }

    let mut mismatches = Vec::new();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let heads: Vec<usize> = serde_json::from_value(row["heads"].clone()).unwrap();
        let main = serde_json::from_value(row["main"].clone()).unwrap();
        let selection = EditorSelection::new(
            heads
                .into_iter()
                .map(|at| SelectionRange::new(at, at))
                .collect(),
            main,
        )
        .unwrap();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([
                markdown(MarkdownConfig {
                    add_keymap: false,
                    ..MarkdownConfig::default()
                }),
                ALLOW_MULTIPLE_SELECTIONS.of(true),
            ]),
        )
        .unwrap();
        state
            .update(Transaction::default().with_selection(selection))
            .unwrap();

        let actual = if let Some(transaction) = delete_markup_backward(&state).unwrap() {
            let changes = json!(
                transaction
                    .changes()
                    .changes()
                    .map(|(range, insert)| (range.start, range.end, insert))
                    .collect::<Vec<_>>()
            );
            let event = json!(transaction.user_event());
            let scroll = transaction.scroll_into_view();
            state.update(transaction).unwrap();
            let selection = state.selection();
            let heads: Vec<_> = selection
                .ranges()
                .iter()
                .map(|range| range.head())
                .collect();
            json!({"changes": changes, "text": state.text().as_str(), "heads": heads,
                "main": selection.main_index(), "event": event, "scroll": scroll})
        } else {
            Value::Null
        };
        if actual != row["result"] {
            mismatches.push(format!("{name}: expected {}, got {actual}", row["result"]));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
