//! Replay metadata extender traces from @codemirror/state 6.7.6.

use std::sync::{Arc, Mutex};

use codemirror_state::{
    AnnotationType, Assoc, EditorSelection, EditorState, Extension, MapMode, StateEffectType,
    Transaction, TransactionCoordinates, TransactionExtension, transaction_extender,
};
use serde_json::{Value, json};

type Point = (String, usize, usize);

fn effects(tr: &Transaction, point: &StateEffectType<Point>) -> Vec<Value> {
    tr.effects()
        .iter()
        .map(|effect| json!(effect.get(point).unwrap()))
        .collect()
}

fn annotations(tr: &Transaction, annotation: &AnnotationType<String>) -> Vec<String> {
    tr.annotation_values(annotation).cloned().collect()
}

fn check(id: &str) {
    let row = include_str!("fixtures/transaction_extender_effect_mapping.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["id"] == id)
        .unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let point = StateEffectType::with_mapping({
        let events = events.clone();
        move |(name, at, passes): &Point, mapping| {
            let mapped = mapping.map_pos(*at, Assoc::Before, MapMode::Simple);
            events.lock().unwrap().push(json!([
                "map",
                name,
                passes,
                mapping.is_empty(),
                mapping.length(),
                mapping.new_length(),
                mapped
            ]));
            (name != "drop").then_some((name.clone(), mapped?, passes + 1))
        }
    });
    let annotation = AnnotationType::new();
    let head = serde_json::from_value::<usize>(row["head"].clone()).unwrap();
    let extenders = row["extenders"].as_array().unwrap().iter().map(|value| {
        let name = value.as_str().unwrap().to_owned();
        let events = events.clone();
        let point = point.clone();
        let annotation = annotation.clone();
        transaction_extender(move |_, tr| {
            events.lock().unwrap().push(json!([
                "extend",
                name,
                effects(tr, &point),
                annotations(tr, &annotation),
                tr.scroll_into_view()
            ]));
            match name.as_str() {
                "skip" => TransactionExtension::default(),
                "scroll" => TransactionExtension {
                    scroll_into_view: true,
                    ..Default::default()
                },
                "annotation" => TransactionExtension {
                    annotations: vec![annotation.of(name.clone())],
                    ..Default::default()
                },
                _ => TransactionExtension {
                    effects: vec![point.of((name.clone(), head, 0))],
                    ..Default::default()
                },
            }
        })
    });
    let source = row["source"].as_str().unwrap();
    let mut state = EditorState::with_extensions(source, Extension::group(extenders)).unwrap();
    let (from, to, insert): (usize, usize, String) =
        serde_json::from_value(row["edit"].clone()).unwrap();
    let mut spec = Transaction::new(state.changes([(from..to, insert)]).unwrap())
        .with_selection(EditorSelection::single(head, head))
        .with_effects(
            row["input"]
                .as_array()
                .unwrap()
                .iter()
                .map(|name| point.of((name.as_str().unwrap().to_owned(), head, 0))),
        )
        .with_annotation(annotation.of("base".to_owned()))
        .with_time(42);
    if row["filter"] == false {
        spec = spec.without_filtering();
    }
    let tr = state
        .resolve_transaction_specs([(TransactionCoordinates::Original, spec)])
        .unwrap();
    assert_eq!(state.text().as_str(), source);
    assert_eq!(json!(effects(&tr, &point)), row["effects"], "{id}");
    assert_eq!(
        json!(annotations(&tr, &annotation)),
        row["annotations"],
        "{id}"
    );
    assert_eq!(json!(tr.scroll_into_view()), row["scroll"], "{id}");
    assert_eq!(json!(tr.time()), row["time"], "{id}");
    state.apply_resolved(tr).unwrap();
    assert_eq!(json!(state.selection().main().head()), row["head"], "{id}");
    assert_eq!(json!(state.text().as_str()), row["result"], "{id}");
    assert_eq!(json!(*events.lock().unwrap()), row["events"], "{id}");
}

#[test]
fn metadata_only_extenders_remap_candidate_effects() {
    check("metadata-only");
}

#[test]
fn extenders_remap_accumulated_and_new_effects_in_order_without_filters() {
    check("stacked-effects");
}

#[test]
fn an_extender_maps_effects_in_an_empty_result_document() {
    check("empty-result");
}

#[test]
fn an_extender_without_additions_does_not_map_effects() {
    check("no-additions");
}
