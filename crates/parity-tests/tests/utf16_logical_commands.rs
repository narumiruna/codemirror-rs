use codemirror_rs::{
    Assoc, Transaction,
    utf16::{
        EditorSelection, EditorState, StateConfig, Text, TextInput,
        commands::{cursor_char_logical, select_char_logical},
    },
};
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

fn assoc(value: &Value) -> Option<Assoc> {
    match value.as_i64() {
        Some(-1) => Some(Assoc::Before),
        Some(1) => Some(Assoc::After),
        _ => None,
    }
}

fn show(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|r| {
            let sign = match r.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            assert!(
                r.goal_column().is_none(),
                "logical motion clears goal columns"
            );
            json!([
                r.anchor(),
                r.head(),
                sign,
                r.undirectional(),
                r.bidi_level(),
                Value::Null
            ])
        })
        .collect();
    json!({"main":selection.main_index(), "ranges":ranges})
}

#[test]
fn logical_char_commands_match_pinned_selection_and_scroll_requests() {
    for row in include_str!("fixtures/utf16_logical_commands.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let ranges = row["ranges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let (anchor, head) = (number(&r[0]), number(&r[1]));
                if r[2] == true {
                    EditorSelection::undirectional_range(anchor, head)
                } else {
                    EditorSelection::range(anchor, head, r[3].as_f64(), None, assoc(&r[4]))
                }
            })
            .collect();
        let initial = EditorSelection::new(ranges, number(&row["main"])).unwrap();
        let state = EditorState::new_with_config(
            TextInput::Text(&text),
            initial,
            StateConfig::new(&[], true),
        )
        .unwrap();
        for step in row["steps"].as_array().unwrap() {
            let direction = assoc(&step["direction"]).unwrap();
            let plan = if step["extend"] == true {
                select_char_logical(&state, direction)
            } else {
                cursor_char_logical(&state, direction)
            }
            .unwrap();
            let result = if let Some(plan) = plan {
                let changes = plan.changes.to_json();
                let scroll = plan.scroll_into_view;
                let accepted = state
                    .resolve_transaction(&[plan.as_spec()])
                    .unwrap()
                    .apply(&state)
                    .unwrap();
                assert_eq!(
                    accepted
                        .annotation(Transaction::user_event_annotation())
                        .map(String::as_str),
                    Some("select")
                );
                assert!(accepted.inverse.is_empty(), "{name}");
                assert_eq!(accepted.state.text(), &text, "{name}");
                json!({"selection":show(accepted.state.selection()),"scroll":scroll,"changes":changes})
            } else {
                Value::Null
            };
            assert_eq!(
                result, step["dispatch"],
                "{name} {direction:?}, extend {}",
                step["extend"]
            );
        }
    }
}
