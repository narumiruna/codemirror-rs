use codemirror_rs::{
    Assoc, EditorState,
    view::{
        EditorView, PointerClick, PointerHit, PointerSelection,
        keymap::{KeyModifiers, KeyPlatform},
    },
};
use serde_json::{Value, json};

fn assoc(side: Option<Assoc>) -> i8 {
    match side {
        Some(Assoc::Before) => -1,
        Some(Assoc::After) => 1,
        None => 0,
    }
}

#[test]
fn pointer_drag_goal_and_association_match_the_pinned_view() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/view_pointer_drag_goal.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc = row["doc"].as_str().unwrap();
        let mut view = EditorView::new(EditorState::new(doc));
        let steps = row["steps"].as_array().unwrap();
        let hit = |step: &Value| PointerHit {
            position: usize::try_from(step["at"].as_u64().unwrap()).unwrap(),
            side: if step["side"] == -1 {
                Assoc::Before
            } else {
                Assoc::After
            },
        };
        let pointer = PointerSelection::start(
            view.state(),
            PointerClick {
                button: 0,
                detail: usize::try_from(row["detail"].as_u64().unwrap()).unwrap(),
                platform: KeyPlatform::Linux,
                modifiers: KeyModifiers {
                    shift: row["shift"] == true,
                    ..KeyModifiers::default()
                },
            },
            hit(&steps[0]),
        )
        .unwrap()
        .unwrap();
        for (index, step) in steps.iter().enumerate() {
            let transaction = pointer
                .transaction(view.state(), hit(step), |_| None, &[], false)
                .unwrap();
            let fired = transaction.is_some();
            if let Some(tr) = transaction {
                assert!(tr.is_user_event("select.pointer"));
                assert!(tr.changes().is_empty() && !tr.scroll_into_view());
                view.update(tr, (), |_| (None, ())).unwrap();
                assert_eq!(view.state().text().as_str(), doc);
                assert!(view.take_scroll_request().is_none());
            }
            let range = view.state().selection().main();
            let actual = json!([
                range.anchor(),
                range.head(),
                assoc(range.assoc()),
                range.goal_column(),
                range.undirectional()
            ]);
            let expected = &step["range"];
            if json!(fired) != step["fired"]
                || [0, 1, 2, 4].iter().any(|&i| actual[i] != expected[i])
                || range.goal_column() != expected[3].as_f64()
            {
                mismatches.push(format!(
                    "{} step {index}: expected fired={} {expected}; got fired={fired} {actual}",
                    row["name"].as_str().unwrap(),
                    step["fired"]
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
