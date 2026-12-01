use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditorSelection, EditorState, Extension, SelectionRange,
    Transaction,
    language::markdown::{
        MarkdownConfig, delete_markup_backward, insert_newline_continue_markup, markdown,
        markdown_snapshot,
    },
    language_data::NativeLanguage,
};
use serde_json::{Value, json};

#[test]
fn markdown_markup_uses_the_quote_gaps_in_html_mounts() {
    let mut rows = include_str!("fixtures/markdown_html_quote_gap.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    for recorded in header["packages"].as_array().unwrap() {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == recorded["name"])
            .unwrap();
        for key in ["name", "version", "integrity", "commit"] {
            assert_eq!(recorded[key], pin[key]);
        }
    }

    for row in rows {
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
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
        let heads: Vec<usize> = serde_json::from_value(row["heads"].clone()).unwrap();
        let main = serde_json::from_value(row["main"].clone()).unwrap();
        let original = EditorSelection::new(
            heads
                .iter()
                .map(|&at| SelectionRange::new(at, at))
                .collect(),
            main,
        )
        .unwrap();
        state
            .update(Transaction::default().with_selection(original.clone()))
            .unwrap();

        let snapshot = markdown_snapshot(&state).unwrap();
        let markdown_sides: Vec<[bool; 2]> = heads
            .iter()
            .map(|&at| {
                [Assoc::Before, Assoc::After].map(|side| {
                    snapshot.markdown_language_presence_at(at, side)
                        == Some(NativeLanguage::Markdown)
                })
            })
            .collect();
        assert_eq!(json!(markdown_sides), row["markdownSides"], "{name}");

        let plan = match row["command"].as_str().unwrap() {
            "enter" => insert_newline_continue_markup,
            "delete" => delete_markup_backward,
            other => panic!("unknown command: {other}"),
        };
        let transaction = plan(&state).unwrap();
        assert_eq!(state.text().as_str(), source, "{name}");
        assert_eq!(state.selection(), &original, "{name}");
        let actual = if let Some(transaction) = transaction {
            let result = json!({
                "changes": transaction.changes().changes()
                    .map(|(range, text)| (range.start, range.end, text)).collect::<Vec<_>>(),
                "event": transaction.user_event(),
                "scroll": transaction.scroll_into_view(),
            });
            state.update(transaction).unwrap();
            let mut result = result;
            result["text"] = json!(state.text().as_str());
            result["main"] = json!(state.selection().main_index());
            result["heads"] = json!(
                state
                    .selection()
                    .ranges()
                    .iter()
                    .map(|range| range.head())
                    .collect::<Vec<_>>()
            );
            result
        } else {
            Value::Null
        };
        assert_eq!(actual, row["result"], "{name}");
    }
}
