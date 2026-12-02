use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, History, SelectionRange,
    Transaction,
    language::markdown::{
        MarkdownConfig, MarkdownNewlineConfig, delete_markup_backward,
        insert_newline_continue_markup, insert_newline_continue_markup_command, markdown,
        markdown_snapshot,
    },
    language_data::NativeSyntax,
};
use serde_json::{Value, json};

#[test]
fn markup_commands_on_blank_quote_lines_match_the_pinned_package() {
    let mut rows = include_str!("fixtures/markdown_blank_quote_markup.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    for pin in header["packages"].as_array().unwrap() {
        let expected = ["packages", "referenceDependencies"]
            .into_iter()
            .flat_map(|category| manifest[category].as_array().unwrap())
            .find(|expected| expected["name"] == pin["name"])
            .unwrap();
        for key in ["version", "integrity", "commit"] {
            assert_eq!(pin[key], expected[key], "{}: {key}", pin["name"]);
        }
    }

    let tight_enter = insert_newline_continue_markup_command(MarkdownNewlineConfig {
        non_tight_lists: false,
    });
    let mut differences = Vec::new();
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let source = row["source"].as_str().unwrap();
        let heads: Vec<usize> = serde_json::from_value(row["heads"].clone()).unwrap();
        let selection = EditorSelection::new(
            heads
                .into_iter()
                .map(|at| SelectionRange::new(at, at))
                .collect(),
            serde_json::from_value(row["main"].clone()).unwrap(),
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
            .update(Transaction::default().with_selection(selection.clone()))
            .unwrap();
        let snapshot = markdown_snapshot(&state).unwrap();
        let NativeSyntax::Markdown(doc) = snapshot.syntax() else {
            panic!("expected Markdown")
        };
        let nodes: Vec<_> = doc
            .nodes()
            .map(|node| {
                let range = node.range();
                (node.kind().name(), range.start, range.end)
            })
            .collect();
        let plan = match row["command"].as_str().unwrap() {
            "enter" => insert_newline_continue_markup(&state),
            "tight" => tight_enter(&state),
            "delete" => delete_markup_backward(&state),
            _ => unreachable!(),
        }
        .unwrap();
        let result = if let Some(transaction) = plan {
            let changes: Vec<_> = transaction
                .changes()
                .changes()
                .map(|(range, insert)| (range.start, range.end, insert))
                .collect();
            let changes = json!(changes);
            let event = json!(transaction.user_event());
            let scroll = transaction.scroll_into_view();
            let mut history = History::new(state);
            history.update(transaction, (), |_| (None, ())).unwrap();
            let next = history.state();
            let heads: Vec<_> = next
                .selection()
                .ranges()
                .iter()
                .map(|range| range.head())
                .collect();
            let recorded = json!({"changes": changes, "event": event, "scroll": scroll,
                "text": next.text().as_str(), "heads": heads, "main": next.selection().main_index()});
            assert_eq!(history.undo_depth(), 1, "{name}");
            assert!(history.undo().is_some(), "{name}");
            assert_eq!(history.state().text().as_str(), source, "{name}");
            assert_eq!(history.state().selection(), &selection, "{name}");
            recorded
        } else {
            Value::Null
        };
        for (key, actual) in [("nodes", json!(nodes)), ("result", result)] {
            if row[key] != actual {
                differences.push(format!(
                    "{name}: {key}\n  expected {}\n  actual   {actual}",
                    row[key]
                ));
            }
        }
    }
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}
