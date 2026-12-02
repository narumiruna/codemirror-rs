use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    SelectionRange, Text,
    view::{ClipboardLinewiseMemory, plan_clipboard_copy, plan_clipboard_paste},
};
use serde_json::{Value, json};

fn create(lines: &Value, heads: &[usize], separator: &str) -> EditorState {
    let lines: Vec<_> = lines
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    let selection = EditorSelection::new(
        heads
            .iter()
            .map(|&at| SelectionRange::new(at, at))
            .collect(),
        0,
    )
    .unwrap();
    EditorState::create_from_text(
        Text::from_lines(&lines),
        Some(selection),
        Extension::group([
            ALLOW_MULTIPLE_SELECTIONS.of(true),
            LINE_SEPARATOR.of(separator.into()),
        ]),
    )
    .unwrap()
}

#[test]
fn clipboard_paste_preserves_recorded_lines_and_matches_linewise_copy() {
    let mut mismatches = Vec::new();
    for row in include_str!("fixtures/view_clipboard_stored_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let mut memory = ClipboardLinewiseMemory::default();
        let input = row["input"].as_str().unwrap();
        let separator = row["separator"].as_str().unwrap();
        if let Some(lines) = row.get("copyLines") {
            let origin = create(lines, &[1], separator);
            let copy = plan_clipboard_copy(&origin).unwrap().unwrap();
            assert!(copy.is_linewise());
            assert_eq!(copy.text(), input);
            memory.record_copy(&copy);
        }
        let heads: Vec<usize> = serde_json::from_value(row["heads"].clone()).unwrap();
        let mut state = create(&row["lines"], &heads, separator);
        let tx = plan_clipboard_paste(&state, input, &memory)
            .unwrap()
            .unwrap();
        let changes: Vec<_> = tx
            .changes()
            .text_changes()
            .map(|(range, text)| json!([range.start, range.end, text.to_lines()]))
            .collect();
        let scroll = tx.scroll_into_view();
        let event = tx.user_event().map(str::to_owned);
        state.update(tx).unwrap();
        let carets = state
            .selection()
            .ranges()
            .iter()
            .map(|range| range.head())
            .collect::<Vec<_>>();
        let actual = json!({"changes": changes, "lines": state.text().to_lines(), "carets": carets,
            "event": event, "scroll": scroll});
        if actual != row["expected"] {
            mismatches.push(format!(
                "{}: expected {}, got {actual}",
                row["name"], row["expected"]
            ));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
