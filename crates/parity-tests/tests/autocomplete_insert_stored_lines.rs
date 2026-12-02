use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    SelectionRange, Text, autocomplete::insert_completion_text,
};
use serde_json::{Value, json};

#[test]
fn completion_keeps_structured_insertions_and_compares_logical_ranges() {
    let mut failures = Vec::new();
    for row in include_str!("fixtures/autocomplete_insert_stored_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let heads: Vec<usize> = serde_json::from_value(row["heads"].clone()).unwrap();
        let main: usize = serde_json::from_value(row["main"].clone()).unwrap();
        let selection = EditorSelection::new(
            heads
                .into_iter()
                .map(|at| SelectionRange::new(at, at))
                .collect(),
            main,
        )
        .unwrap();
        let mut state = EditorState::create_from_text(
            Text::from_lines(&lines),
            Some(selection),
            Extension::group([
                ALLOW_MULTIPLE_SELECTIONS.of(true),
                LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
            ]),
        )
        .unwrap();
        let [from, to]: [usize; 2] = serde_json::from_value(row["range"].clone()).unwrap();
        let tx = insert_completion_text(&state, from..to, row["insert"].as_str().unwrap()).unwrap();
        let changes: Vec<_> = tx
            .changes()
            .text_changes()
            .map(|(range, text)| json!([range.start, range.end, text.to_lines()]))
            .collect();
        let event = tx.user_event().map(str::to_owned);
        let scroll = tx.scroll_into_view();
        state.update(tx).unwrap();
        let carets = state
            .selection()
            .ranges()
            .iter()
            .map(|range| range.head())
            .collect::<Vec<_>>();
        let actual = json!({"changes": changes, "lines": state.text().to_lines(), "carets": carets,
            "main": state.selection().main_index(), "event": event, "scroll": scroll});
        if actual != row["expected"] {
            failures.push(format!(
                "{}: expected {}, got {actual}",
                row["name"], row["expected"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
