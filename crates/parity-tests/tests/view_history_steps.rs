use std::sync::{Arc, LazyLock, Mutex};

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, StateEffectType, Transaction,
    TransactionExtension, inverted_effects, transaction_extender,
    view::{EditorView, TransactionStep, update_listener},
};
use serde_json::{Value, json};

static MARK: LazyLock<StateEffectType<String>> = LazyLock::new(StateEffectType::new);

fn report(step: &TransactionStep) -> Value {
    let transaction = &step.transaction;
    let changes: Vec<_> = transaction
        .changes()
        .changes()
        .map(|(range, text)| json!([range.start, range.end, text]))
        .collect();
    let main = step.state.selection().main();
    json!({"before": step.start_state.text().as_str(), "after": step.state.text().as_str(),
        "edits": changes, "selection": [main.anchor(), main.head()], "event": transaction.user_event(),
        "timed": transaction.time().is_some(), "reveal": transaction.scroll_into_view(),
        "marks": transaction.effects().iter().filter_map(|effect|effect.get(&MARK)).collect::<Vec<_>>()})
}

#[test]
fn view_listener_receives_text_and_selection_history_transactions() {
    for line in include_str!("fixtures/view_history_steps.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let state = EditorState::with_extensions(
            row["raw"].as_str().unwrap(),
            Extension::group([
                inverted_effects(|_, transaction, _| {
                    transaction
                        .effects()
                        .iter()
                        .filter_map(|effect| effect.get(&MARK))
                        .map(|value| {
                            MARK.of(if value == "forward" {
                                "back"
                            } else {
                                "forward"
                            }
                            .to_owned())
                        })
                        .collect()
                }),
                update_listener(move |update| {
                    assert!(update.input_steps.is_empty());
                    log.lock()
                        .unwrap()
                        .push(update.transactions.iter().map(report).collect::<Vec<_>>());
                    Ok(())
                }),
            ]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        for step in row["steps"].as_array().unwrap() {
            let kind = step["kind"].as_str().unwrap();
            let proposal = &step["proposal"];
            let accepted = match kind {
                "edit" | "select" => {
                    let head = proposal["head"].as_u64().unwrap().try_into().unwrap();
                    let mut transaction = Transaction::default()
                        .with_time(proposal["time"].as_u64().unwrap())
                        .with_selection(EditorSelection::single(head, head));
                    if kind == "edit" {
                        let (from, to, text): (usize, usize, String) =
                            serde_json::from_value(proposal["edit"].clone()).unwrap();
                        transaction = transaction
                            .with_changes(ChangeSet::single(Change::new(from..to, text)).unwrap())
                            .with_user_event("input.type");
                        if let Some(effect) = proposal["effect"].as_str() {
                            transaction = transaction.with_effects([MARK.of(effect.to_owned())]);
                        }
                    } else {
                        transaction = transaction.with_user_event("select");
                    }
                    view.update(transaction, (), |_| (None, ())).is_ok()
                }
                "undo" => view.undo().is_some(),
                "redo" => view.redo().is_some(),
                "undoSelection" => view.undo_selection(()).is_some(),
                "redoSelection" => view.redo_selection(()).is_some(),
                _ => panic!("unknown {kind}"),
            };
            let captured = std::mem::take(&mut *seen.lock().unwrap());
            let name = &row["name"];
            assert_eq!(json!(accepted), step["accepted"], "{name}: {kind}");
            if step["report"].is_null() {
                assert!(captured.is_empty(), "{name}: {kind}");
            } else {
                assert_eq!(json!(captured), json!([[step["report"]]]), "{name}: {kind}");
            }
            assert_eq!(json!(view.undo_depth()), step["undo"], "{name}: {kind}");
            assert_eq!(json!(view.redo_depth()), step["redo"], "{name}: {kind}");
        }
    }
}

#[test]
fn replay_time_is_available_to_extenders_before_effects_apply() {
    let times = Arc::new(Mutex::new(Vec::new()));
    let seen = times.clone();
    let state = EditorState::with_extensions(
        "a",
        transaction_extender(move |_, transaction| {
            if matches!(transaction.user_event(), Some("undo" | "redo")) {
                seen.lock().unwrap().push(transaction.time());
            }
            TransactionExtension::default()
        }),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let changes = ChangeSet::single(Change::new(0..0, "猫")).unwrap();
    view.update(Transaction::new(changes).with_time(10), (), |_| (None, ()))
        .unwrap();
    assert_eq!(view.undo(), Some(()));
    assert_eq!(view.redo(), Some(()));
    let times = times.lock().unwrap();
    assert_eq!(times.len(), 2);
    assert!(times.iter().all(Option::is_some));
}

#[test]
fn a_listener_installed_by_replay_sees_that_update() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let listener = update_listener(move |update| {
        let [step] = update.transactions else {
            panic!("expected exactly one recorded replay step");
        };
        seen.lock().unwrap().push((
            step.transaction.user_event().unwrap().to_owned(),
            update.start_state.text().as_str().to_owned(),
        ));
        Ok(())
    });
    let state = EditorState::with_extensions(
        "a",
        inverted_effects(move |_, transaction, _| {
            if transaction.user_event() == Some("input.type") {
                vec![listener.clone().append()]
            } else {
                Vec::new()
            }
        }),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let change = ChangeSet::single(Change::new(0..0, "猫")).unwrap();
    view.update(
        Transaction::new(change).with_user_event("input.type"),
        (),
        |_| (None, ()),
    )
    .unwrap();
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(view.undo(), Some(()));
    assert_eq!(
        *calls.lock().unwrap(),
        [("undo".to_owned(), "猫a".to_owned())]
    );
}
