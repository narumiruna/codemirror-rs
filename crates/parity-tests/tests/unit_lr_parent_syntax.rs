use codemirror_rs::{
    Transaction,
    language::lezer::select_lr_parent_syntax_utf16,
    language_data::{go_language, json_language, lezer_language, wast_language},
    utf16::{EditorSelection, EditorState, Extension, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn extension(kind: &str) -> Extension {
    match kind {
        "go" => go_language().utf16_extension(),
        "lezer" => lezer_language().utf16_extension(),
        "json" => json_language().utf16_extension(),
        "wast" => wast_language().utf16_extension(),
        _ => panic!("unknown language {kind}"),
    }
}

#[test]
fn expanding_unit_selections_uses_only_the_active_lr_syntax() {
    for line in include_str!("fixtures/unit_lr_parent_syntax.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let selection = EditorSelection::from_json(&row["selection"].to_string()).unwrap();
        let mut state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            selection,
            Extension::group([
                extension(row["name"].as_str().unwrap()),
                extension(row["competing"].as_str().unwrap()),
                StateConfig::new(&[], true).into(),
            ]),
        )
        .unwrap();
        let before = state.clone();
        for (i, expected) in row["steps"].as_array().unwrap().iter().enumerate() {
            let result = select_lr_parent_syntax_utf16(&state).unwrap();
            let actual = result.map_or(Value::Null, |plan| {
                assert!(plan.changes.is_empty());
                let selection = plan.selection.as_ref().unwrap();
                let selection_json: Value = serde_json::from_str(&selection.to_json()).unwrap();
                let directions: Vec<_> = selection.ranges().iter().map(|r| r.undirectional()).collect();
                let values = json!({"selection": selection_json, "directions": directions,
                    "event": plan.annotation(Transaction::user_event_annotation()), "scroll": plan.scroll_into_view});
                state = plan.apply(&state).unwrap().state;
                assert_eq!(state.text(), &text);
                values
            });
            assert_eq!(
                &actual,
                expected,
                "{} starting from {} step {}",
                row["name"],
                row["selection"],
                i + 1
            );
        }
        let retained: Value = serde_json::from_str(&before.selection().to_json()).unwrap();
        assert_eq!(retained, row["selection"]);
    }
}

#[test]
fn no_unit_attachment_means_no_syntax_expansion() {
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    assert!(select_lr_parent_syntax_utf16(&state).unwrap().is_none());
}
