use codemirror_rs::autocomplete::{
    Snippet,
    snippet::utf16::{
        has_next_snippet_field, has_previous_snippet_field, insert_snippet, next_snippet_field,
        select_snippet_field_at,
    },
};
use codemirror_rs::utf16::{
    Change, ChangeSet, EditorSelection, EditorState, StateConfig, Text, TextInput, TransactionPlan,
};
use serde_json::{Value, json};

#[test]
fn pointer_selection_matches_the_pinned_browser_fixture() {
    let fixture = include_str!("fixtures/snippet_pointer.jsonl");
    for line in fixture.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let template = Snippet::parse(row["template"].as_str().unwrap());
        let initial: Vec<u16> = row["source"].as_str().unwrap().encode_utf16().collect();
        let mut state = EditorState::new_with_extensions(
            TextInput::Units(&initial),
            EditorSelection::single(0, 0),
            StateConfig::new(&[], true).into(),
        )
        .unwrap();
        for step in row["steps"].as_array().unwrap() {
            let before = String::from_utf16(&state.text().to_units()).unwrap();
            let unit_at = |value: &Value| {
                before[..value.as_u64().unwrap() as usize]
                    .encode_utf16()
                    .count()
            };
            let action = &step["action"];
            let plan = if action["insert"] == true {
                let pos = state.text().len();
                Some(insert_snippet(&state, &template, pos..pos, &[32, 32]).unwrap())
            } else if action["next"] == true {
                next_snippet_field(&state).unwrap()
            } else if let Some(edit) = action["edit"].as_array() {
                let change = Change::new(
                    unit_at(&edit[0])..unit_at(&edit[1]),
                    Text::from_units(&edit[2].as_str().unwrap().encode_utf16().collect::<Vec<_>>())
                        .unwrap(),
                );
                Some(TransactionPlan::new(
                    ChangeSet::of(state.text().len(), [change]).unwrap(),
                ))
            } else if action["click"].is_null() {
                None
            } else {
                select_snippet_field_at(&state, unit_at(&action["click"])).unwrap()
            };
            assert_eq!(json!(plan.is_some()), step["handled"]);
            assert_eq!(
                json!(plan.as_ref().is_some_and(|plan| plan.scroll_into_view)),
                step["scroll"]
            );
            if let Some(plan) = plan {
                state = plan.apply(&state).unwrap().state;
            }
            assert_eq!(
                String::from_utf16(&state.text().to_units()).unwrap(),
                step["doc"]
            );
            assert_eq!(
                json!(has_next_snippet_field(&state).unwrap()),
                step["hasNext"]
            );
            assert_eq!(
                json!(has_previous_snippet_field(&state).unwrap()),
                step["hasPrev"]
            );
            let doc = step["doc"].as_str().unwrap();
            let expected = step["selection"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| {
                    [0, 1].map(|i| {
                        doc[..pair[i].as_u64().unwrap() as usize]
                            .encode_utf16()
                            .count()
                    })
                })
                .collect::<Vec<_>>();
            let selection = state
                .selection()
                .ranges()
                .iter()
                .map(|range| [range.anchor(), range.head()])
                .collect::<Vec<_>>();
            assert_eq!(selection, expected, "{}: {action}", row["name"]);
        }
    }
}

#[test]
fn hit_test_accepts_a_position_inside_a_surrogate_pair() {
    let start = EditorState::new_with_extensions(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(1, 1),
        Default::default(),
    )
    .unwrap();
    let template = Snippet::parse("${1:x} ${2:😀} ${0}");
    let state = insert_snippet(&start, &template, 1..1, &[32, 32])
        .unwrap()
        .apply(&start)
        .unwrap()
        .state;
    assert!(
        select_snippet_field_at(&state, state.text().len() + 1)
            .unwrap()
            .is_none()
    );
    let next = select_snippet_field_at(&state, 4)
        .unwrap()
        .unwrap()
        .apply(&state)
        .unwrap()
        .state;
    assert_eq!(
        next.selection().main().from()..next.selection().main().to(),
        3..5
    );
    assert_eq!(
        next.text().to_units(),
        [0xd800, 120, 32, 0xd83d, 0xde00, 32]
    );
}
