use std::{
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use codemirror_state::{
    Change, ChangePermission, ChangeSet, EditorState, Extension, Transaction,
    TransactionCoordinates::Original, TransactionExtension, TransactionFilterResult, change_filter,
    transaction_extender, transaction_spec_filter,
};
use serde_json::{Value, json};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
        .try_into()
        .unwrap()
}

fn insert(value: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(3..3, value)).unwrap())
}

#[test]
fn stamps_resolved_specs_before_hooks_and_keeps_explicit_times() {
    for line in include_str!("fixtures/transaction_spec_time.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let hooks = Arc::new(Mutex::new(Vec::new()));
        let filter_mode = mode.to_owned();
        let mut state = EditorState::with_extensions(
            "舟\nx",
            Extension::group([
                change_filter({
                    let hooks = hooks.clone();
                    move |_, tr| {
                        hooks.lock().unwrap().push(("change", tr.time()));
                        ChangePermission::Allow
                    }
                }),
                transaction_spec_filter({
                    let hooks = hooks.clone();
                    move |_, tr| {
                        hooks.lock().unwrap().push(("filter", tr.time()));
                        Ok(match filter_mode.as_str() {
                            "replacement" => TransactionFilterResult::Specs(vec![(
                                Original,
                                insert("R").with_time(37),
                            )]),
                            "veto" => TransactionFilterResult::Specs(vec![]),
                            _ => TransactionFilterResult::Transaction(tr),
                        })
                    }
                }),
                transaction_extender({
                    let hooks = hooks.clone();
                    move |_, tr| {
                        hooks.lock().unwrap().push(("extend", tr.time()));
                        TransactionExtension::default()
                    }
                }),
            ]),
        )
        .unwrap();
        let explicit = |time| Transaction::default().with_time(time);
        let draft = insert("X");
        let specs = match mode {
            "empty specs" => vec![],
            "first explicit zero" => vec![explicit(0), draft.clone(), explicit(65)],
            "late explicit time" => vec![draft.clone(), explicit(65)],
            "no filter" => vec![draft.clone().without_filtering()],
            "replacement" | "veto" => vec![explicit(11), draft.clone()],
            _ => vec![draft.clone()],
        };
        let start = now();
        let resolved = state
            .resolve_transaction_specs(specs.into_iter().map(|s| (Original, s)))
            .unwrap();
        let end = now();
        assert_eq!(draft.time(), None, "{mode}: raw draft is unchanged");
        let time = resolved.time().expect("resolved timestamp");
        let normalize = |value: u64| {
            if (start..=end).contains(&value) {
                assert_eq!(value, time, "{mode}: all hooks share one auto timestamp");
                json!(["auto", 0])
            } else {
                json!(value)
            }
        };
        assert_eq!(normalize(time), row["time"], "{mode}: final time");
        let calls = hooks
            .lock()
            .unwrap()
            .iter()
            .map(|&(hook, timestamp)| json!([hook, normalize(timestamp.expect("hook time"))]))
            .collect::<Vec<_>>();
        state.apply_resolved(resolved).unwrap();
        assert_eq!(
            state.text().as_str(),
            row["text"].as_str().unwrap(),
            "{mode}: doc"
        );
        assert_eq!(json!(calls), row["hooks"], "{mode}: hook order");
        assert_eq!(
            hooks.lock().unwrap().len(),
            calls.len(),
            "{mode}: no hooks on apply"
        );
    }
}

#[test]
fn stamps_spec_resolution_without_extensions_but_leaves_raw_drafts_untimed() {
    let state = EditorState::new("");
    let start = now();
    let tr = state.resolve_transaction_specs([]).unwrap();
    assert!((start..=now()).contains(&tr.time().unwrap()));
    assert_eq!(
        state
            .filter_transaction(Transaction::default())
            .unwrap()
            .time(),
        None
    );
}
