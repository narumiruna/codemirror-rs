use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditError, EditorSelection, EditorState, LINE_SEPARATOR,
    SelectionRange, Text, Transaction,
    view::{ClipboardLinewiseMemory, plan_clipboard_copy, plan_clipboard_paste},
};
use serde_json::{Value, json};

#[test]
fn stock_linewise_clipboard_uses_logical_lines_in_a_raw_text_snapshot() {
    let mut memory = ClipboardLinewiseMemory::default();
    for line in include_str!("fixtures/view_clipboard_raw_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["source"].as_str().unwrap();
        let initial: Vec<usize> = serde_json::from_value(row["initial"].clone()).unwrap();
        let selection = EditorSelection::new(
            initial
                .into_iter()
                .map(|at| SelectionRange::new(at, at))
                .collect(),
            0,
        )
        .unwrap();
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(selection),
            ALLOW_MULTIPLE_SELECTIONS.of(true),
        )
        .unwrap();
        let kind = row["kind"].as_str().unwrap();
        let plan = if kind == "paste" {
            plan_clipboard_paste(&state, row["text"].as_str().unwrap(), &memory).unwrap()
        } else {
            let copy = plan_clipboard_copy(&state).unwrap().unwrap();
            assert_eq!(copy.text(), row["clipboard"], "{kind} {source:?}");
            assert!(copy.is_linewise());
            memory.record_copy(&copy);
            if kind == "cut" {
                copy.cut_transaction(&state).unwrap()
            } else {
                None
            }
        };
        let edits: Vec<_> = plan
            .iter()
            .flat_map(|tr| tr.changes().changes())
            .map(|(range, text)| json!([range.start, range.end, text]))
            .collect();
        assert_eq!(json!(edits), row["edits"], "{kind} {source:?}");
        assert_eq!(
            json!(plan.as_ref().and_then(Transaction::user_event)),
            row["event"]
        );
        assert_eq!(
            json!(plan.as_ref().is_some_and(Transaction::scroll_into_view)),
            row["scroll"]
        );
        if let Some(plan) = plan {
            state.update(plan).unwrap();
        }
        assert_eq!(state.text().as_str(), row["after"]);
        let cursors: Vec<_> = state
            .selection()
            .ranges()
            .iter()
            .map(|r| {
                let assoc = match r.assoc() {
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                    None => 0,
                };
                [i64::try_from(r.head()).unwrap(), assoc]
            })
            .collect();
        assert_eq!(json!(cursors), row["cursors"], "{kind} {source:?}");
    }
}

#[test]
fn raw_clipboard_keeps_explicit_separator_policy_and_rejects_joining_breaks() {
    let raw = Text::new("a\r\rx");
    let native = EditorState::create_from_text(
        raw.clone(),
        Some(EditorSelection::single(2, 2)),
        LINE_SEPARATOR.of("\n".to_owned()),
    )
    .unwrap();
    assert_eq!(
        plan_clipboard_copy(&native).unwrap().unwrap().text(),
        "a\r\rx"
    );
    let copy = plan_clipboard_copy(&EditorState::new("")).unwrap().unwrap();
    let mut memory = ClipboardLinewiseMemory::default();
    memory.record_copy(&copy);
    let projected =
        EditorState::create_from_text(raw, Some(EditorSelection::single(2, 2)), Default::default())
            .unwrap();
    assert_eq!(
        plan_clipboard_paste(&projected, "", &memory).unwrap_err(),
        EditError::InvalidRange
    );
    assert_eq!(projected.text().as_str(), "a\r\rx");
}
