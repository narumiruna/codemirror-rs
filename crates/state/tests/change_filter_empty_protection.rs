//! Replay empty protection lists from @codemirror/state 6.7.6.

use std::sync::{Arc, Mutex};

use codemirror_state::{
    Assoc, ChangePermission, EditorSelection, EditorState, Extension, MapMode, StateEffectType,
    Transaction, change_filter, transaction_filter,
};
use serde_json::{Value, json};

type Point = (&'static str, usize);

fn names(tr: &Transaction, point: &StateEffectType<Point>) -> Vec<&'static str> {
    tr.effects()
        .iter()
        .map(|e| e.get(point).unwrap().0)
        .collect()
}

fn check(id: &str) {
    let row = include_str!("fixtures/change_filter_empty_protection.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["id"] == id)
        .unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let point = StateEffectType::with_mapping({
        let events = events.clone();
        move |&(name, at): &Point, map| {
            let mapped = map.map_pos(at, Assoc::Before, MapMode::Simple);
            events.lock().unwrap().push(json!([
                "map",
                name,
                map.is_empty(),
                map.length(),
                map.new_length(),
                mapped,
            ]));
            (name != "drop").then_some((name, mapped?))
        }
    });
    let permissions = row["permissions"].as_array().unwrap();
    let filters = permissions.iter().enumerate().map(|(i, permission)| {
        let permission = if *permission == true {
            ChangePermission::Allow
        } else {
            assert_eq!(*permission, json!([]));
            ChangePermission::Protect(Vec::new())
        };
        let events = events.clone();
        change_filter(move |_, _| {
            events.lock().unwrap().push(json!(["change", i]));
            permission.clone()
        })
    });
    let observer = transaction_filter({
        let events = events.clone();
        let point = point.clone();
        move |_, tr| {
            events
                .lock()
                .unwrap()
                .push(json!(["transaction", names(&tr, &point)]));
            Ok(tr)
        }
    });
    let source = row["source"].as_str().unwrap();
    let mut state =
        EditorState::with_extensions(source, Extension::group(filters.chain([observer]))).unwrap();
    let edit =
        serde_json::from_value::<Option<(usize, usize, String)>>(row["edit"].clone()).unwrap();
    let head = serde_json::from_value::<usize>(row["head"].clone()).unwrap();
    let changes = state
        .changes(edit.map(|(from, to, insert)| (from..to, insert)))
        .unwrap();
    let mut tr = Transaction::new(changes.clone())
        .with_selection(EditorSelection::single(head, head))
        .with_effects([point.of(("keep", head)), point.of(("drop", head))]);
    if row["filter"] == false {
        tr = tr.without_filtering();
    }
    let tr = state.filter_transaction(tr).unwrap();
    assert_eq!(state.text().as_str(), source);
    assert_eq!(tr.changes(), &changes, "{id}");
    assert_eq!(json!(*events.lock().unwrap()), row["events"], "{id}");
    assert_eq!(json!(names(&tr, &point)), row["effects"], "{id}");
    state.apply_resolved(tr).unwrap();
    assert_eq!(json!(state.selection().main().head()), row["head"], "{id}");
    assert_eq!(json!(state.text().as_str()), row["result"], "{id}");
}

#[test]
fn an_explicit_empty_protection_list_maps_effects_before_transaction_filters() {
    check("empty-protection");
}

#[test]
fn empty_protection_maps_effects_even_without_an_edit() {
    check("empty-protection-no-edit");
}

#[test]
fn multiple_empty_lists_map_effects_once_in_an_empty_result() {
    check("empty-result");
}

#[test]
fn allow_and_bypass_do_not_map_effects() {
    check("allow");
    check("bypass");
}
