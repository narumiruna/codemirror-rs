use std::{
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Compartment, EditorState, Extension, Facet, LINE_SEPARATOR,
    TAB_SIZE, Transaction,
};
use serde_json::{Value, json};

fn replay<I, O>(
    row: &Value,
    policy: &Facet<I, O>,
    input: impl Fn(&Value) -> I,
    output: impl Fn(&O) -> Value,
) where
    I: Send + Sync + 'static,
    O: Send + Sync + 'static,
{
    let install = |values: &Value| {
        Extension::group(
            values
                .as_array()
                .unwrap()
                .iter()
                .map(|v| policy.of(input(v))),
        )
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let slot = Compartment::new();
    let result = Facet::collect();
    let derived = result.compute_with_dependencies(|deps| deps.facet(policy), {
        let calls = calls.clone();
        move |_| Ok(calls.fetch_add(1, Relaxed) + 1)
    });
    let sequences = row["sequences"].as_array().unwrap();
    let mut state = EditorState::with_extensions(
        "é",
        Extension::group([slot.of(install(&sequences[0])), derived]),
    )
    .unwrap();
    let read = |state: &EditorState| {
        json!([
            output(state.context().facet(policy).unwrap().as_ref()),
            state.context().facet(&result).unwrap()[0]
        ])
    };
    let mut steps = vec![read(&state)];
    let old = state.clone();
    for values in &sequences[1..] {
        state
            .update(Transaction::default().with_effects([slot.reconfigure(install(values))]))
            .unwrap();
        steps.push(read(&state));
    }
    assert_eq!(json!(steps), row["steps"], "{}", row["name"]);
    assert_eq!(read(&old), row["steps"][0]);
}

#[test]
fn stock_facet_dependents_follow_value_changes_not_provider_identity() {
    for line in include_str!("fixtures/state_stock_facet_values.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        match row["name"].as_str().unwrap() {
            "tabSize" => replay(
                &row,
                &TAB_SIZE,
                |value| NonZeroUsize::new(value.as_u64().unwrap().try_into().unwrap()).unwrap(),
                |value| json!(value.get()),
            ),
            "lineSeparator" => replay(
                &row,
                &LINE_SEPARATOR,
                |value| value.as_str().unwrap().to_owned(),
                |value| json!(value),
            ),
            "allowMultipleSelections" => replay(
                &row,
                &ALLOW_MULTIPLE_SELECTIONS,
                |value| value.as_bool().unwrap(),
                |value| json!(value),
            ),
            _ => unreachable!(),
        }
    }
}
