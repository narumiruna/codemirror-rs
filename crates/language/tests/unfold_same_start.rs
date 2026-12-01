use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_language::fold::{
    code_folding, fold_effect, fold_service, folded_ranges, toggle_fold, unfold_code, unfold_effect,
};
use codemirror_state::{Change, ChangeSet, EditorState, Extension, Transaction};
use codemirror_view::view::ANNOUNCE;
use serde_json::{Value, json};

fn replay(name: &str) {
    let case = include_str!("fixtures/unfold_same_start.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|case| case["name"] == name)
        .expect("fixture case");
    let doc = case["doc"].as_str().unwrap();
    let queries = Arc::new(AtomicUsize::new(0));
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            code_folding(),
            fold_service({
                let queries = queries.clone();
                move |_, _, _| {
                    queries.fetch_add(1, Ordering::Relaxed);
                    None
                }
            }),
        ]),
    )
    .unwrap();
    for batch in case["batches"].as_array().unwrap() {
        let effects = batch.as_array().unwrap().iter().map(|item| {
            let [from, to]: [usize; 2] = serde_json::from_value(item.clone()).unwrap();
            fold_effect().of(from..to)
        });
        state
            .update(Transaction::default().with_effects(effects))
            .unwrap();
    }
    let insert = case["insert"].as_str().unwrap();
    if !insert.is_empty() {
        let changes = ChangeSet::single(Change::new(0..0, insert)).unwrap();
        state.update(Transaction::new(changes)).unwrap();
    }
    for (index, expected) in case["steps"].as_array().unwrap().iter().enumerate() {
        queries.store(0, Ordering::Relaxed);
        let command = match case["command"].as_str().unwrap() {
            "unfoldCode" => unfold_code(&state),
            "toggleFold" => toggle_fold(&state, |_, _, _| None),
            name => panic!("unknown command: {name}"),
        };
        let handled = command.is_some();
        let mut effects = Vec::new();
        if let Some(transaction) = command {
            for effect in transaction.effects() {
                if let Some(range) = effect.get(unfold_effect()) {
                    effects.push(json!(["unfold", [range.start, range.end]]));
                } else if let Some(message) = effect.get(&ANNOUNCE) {
                    effects.push(json!(["announce", message]));
                }
            }
            state.update(transaction).unwrap();
        }
        let remaining: Vec<_> = folded_ranges(&state)
            .iter(0)
            .map(|fold| [fold.from, fold.to])
            .collect();
        assert_eq!(
            json!({"handled": handled, "effects": effects, "remaining": remaining, "queries": queries.load(Ordering::Relaxed)}),
            *expected,
            "{name}: command step {index}"
        );
    }
}

#[test]
fn one_batch_can_choose_the_longer_fold_first() {
    replay("batch outer first");
}

#[test]
fn one_batch_can_choose_the_shorter_fold_first() {
    replay("batch inner first");
}

#[test]
fn later_outer_fold_wins_after_an_edit() {
    replay("add outer to inner, then map");
}

#[test]
fn later_inner_fold_wins_without_an_edit() {
    replay("add inner to outer");
}

#[test]
fn earlier_start_still_wins() {
    replay("an earlier start wins before a same-start tie");
}
