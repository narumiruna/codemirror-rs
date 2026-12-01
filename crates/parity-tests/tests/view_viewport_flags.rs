use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Text, Transaction,
    view::{EditorView, Viewport, update_listener},
};
use serde_json::{Value, json};

fn viewport(text: &Text, row: &Value) -> Viewport {
    fn range(value: &Value) -> Range<usize> {
        let byte = |n: &Value| usize::try_from(n.as_u64().unwrap()).unwrap();
        byte(&value[0])..byte(&value[1])
    }
    Viewport::new(
        text,
        range(&row["interval"]),
        row["visible"].as_array().unwrap().iter().map(range),
    )
    .unwrap()
}

fn edit(range: Range<usize>, text: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(range, text)).unwrap())
}

#[test]
fn distinguishes_visible_movement_from_mapping_and_hidden_interval_changes() {
    let mut rows = include_str!("fixtures/view_viewport_flags.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let initial = rows.next().unwrap();
    let reports = Arc::new(Mutex::new(Vec::new()));
    let listener = update_listener({
        let reports = reports.clone();
        move |update| {
            reports
                .lock()
                .unwrap()
                .push([update.viewport_changed, update.viewport_moved()]);
            Ok(())
        }
    });
    let state = EditorState::with_extensions(initial["doc"].as_str().unwrap(), listener).unwrap();
    let mut view = EditorView::<()>::new(state);
    view.set_viewport_geometry(viewport(view.state().text(), &initial))
        .unwrap();
    reports.lock().unwrap().clear();

    for row in rows {
        let step = row["step"].as_str().unwrap();
        replay_step(&mut view, &row, step);
        assert_eq!(view.state().text().as_str(), row["doc"], "{step}: document");
        assert_eq!(
            view.viewport(),
            &viewport(view.state().text(), &row),
            "{step}: viewport"
        );
        let observed = std::mem::take(&mut *reports.lock().unwrap());
        assert_eq!(json!(observed), json!([row["flags"]]), "{step}: flags");
    }
}

fn replay_step(view: &mut EditorView<()>, row: &Value, step: &str) {
    let text = view.state().text().as_str();
    let transaction = match step {
        "grow hidden tail" => {
            let at = text.find('~').unwrap() + 4;
            edit(at..at, "界")
        }
        "insert at visible start" => edit(0..0, "🧭"),
        "insert at visible end" => {
            let at = text.find('~').unwrap();
            edit(at..at, "!")
        }
        "split visible range" | "move one visible edge" => {
            // The native host supplies geometry when its replacements change.
            view.set_viewport_geometry(viewport(view.state().text(), row))
                .unwrap();
            return;
        }
        "join by deleting gap" => {
            let start = text.find('-').unwrap();
            edit(start - 1..start + 24, "")
        }
        "selection only" => Transaction::default().with_selection(EditorSelection::single(8, 8)),
        _ => panic!("unknown replay step: {step}"),
    };
    view.update(transaction, (), |_| (None, ())).unwrap();
}
