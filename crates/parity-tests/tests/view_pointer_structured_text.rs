use codemirror_rs::{
    Assoc, EditorState, Extension, LINE_SEPARATOR, Text,
    view::{PointerClick, PointerHit, PointerSelection, keymap::KeyPlatform},
};
use serde_json::{Value, json};

#[test]
fn pointer_selection_uses_stored_lines_and_logical_atomic_widths() {
    for row in include_str!("fixtures/view_pointer_structured_text.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = &row["name"];
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();
        let extension = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.to_owned()));
        let mut state =
            EditorState::create_from_text(Text::from_lines(&lines), None, extension).unwrap();
        let atoms = serde_json::from_value::<Option<[usize; 2]>>(row["atom"].clone())
            .unwrap()
            .map(|[from, to]| from..to)
            .into_iter()
            .collect::<Vec<_>>();
        for step in row["steps"].as_array().unwrap() {
            let hit = PointerHit {
                position: step["hit"].as_u64().unwrap().try_into().unwrap(),
                side: if step["assoc"] == -1 {
                    Assoc::Before
                } else {
                    Assoc::After
                },
            };
            let click = PointerClick {
                button: 0,
                detail: step["detail"].as_u64().unwrap().try_into().unwrap(),
                modifiers: Default::default(),
                platform: KeyPlatform::Linux,
            };
            let gesture = PointerSelection::start(&state, click, hit)
                .unwrap_or_else(|error| panic!("{name}: rejected hit {hit:?}: {error:?}"))
                .unwrap();
            let transaction = gesture
                .transaction(&state, hit, |_| None, &atoms, false)
                .unwrap();
            assert_eq!(json!(transaction.is_some()), step["fired"], "{name} {step}");
            if let Some(transaction) = transaction {
                assert!(transaction.is_user_event("select.pointer"));
                state.update(transaction).unwrap();
            }
            let range = state.selection().main();
            let side = match range.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            assert_eq!(
                json!([range.anchor(), range.head(), side, range.undirectional()]),
                step["selection"],
                "{name} {step}"
            );
        }
    }
}
