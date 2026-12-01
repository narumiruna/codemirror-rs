use std::sync::{Arc, LazyLock, Mutex};

use codemirror_rs::{
    Assoc, Change, ChangeSet, EditError, EditorSelection, EditorState, MapMode, StateEffectType,
    Transaction, transaction_filter,
    view::{ANNOUNCE, EditorView, TransactionStep, ViewUpdate, update_listener},
};
use serde_json::{Value, json};

fn report(update: &ViewUpdate<'_>) -> Value {
    let changed: Vec<_> = update
        .changes
        .changed_ranges()
        .map(|(a, b)| [a.start, a.end, b.start, b.end])
        .collect();
    let steps: Vec<_> = update.transactions.iter().map(step).collect();
    let main = update.state.selection().main();
    json!({"steps": steps, "changed":changed, "final": update.state.text().as_str(),
        "selection":[main.anchor(), main.head()], "docChanged":update.doc_changed(),
        "selectionSet":update.selection_set, "announce":update.announcements().collect::<Vec<_>>()})
}

fn step(step: &TransactionStep) -> Value {
    let tr = &step.transaction;
    let edits: Vec<_> = tr
        .changes()
        .changes()
        .map(|(r, s)| json!([r.start, r.end, s]))
        .collect();
    json!({"before":step.start_state.text().as_str(), "after":step.state.text().as_str(),
        "edits":edits, "selection":tr.selection().map(|s|[s.main().anchor(),s.main().head()]),
        "event":tr.user_event(),"time":tr.time(),"reveal":tr.scroll_into_view(),
        "announce":tr.effects().iter().filter_map(|e|e.get(&ANNOUNCE)).collect::<Vec<_>>()})
}

fn proposal(row: &Value) -> Transaction {
    let changes = row["edits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| {
            let (from, to, text): (usize, usize, String) =
                serde_json::from_value(edit.clone()).unwrap();
            Change::new(from..to, text)
        })
        .collect();
    let mut tr = Transaction::new(ChangeSet::new(changes).unwrap())
        .with_add_to_history(false)
        .with_time(row["time"].as_u64().unwrap())
        .with_user_event(row["event"].as_str().unwrap())
        .with_effects(
            row["announce"]
                .as_array()
                .unwrap()
                .iter()
                .map(|message| ANNOUNCE.of(message.as_str().unwrap().to_owned())),
        );
    if let Some([anchor, head]) =
        serde_json::from_value::<Option<[usize; 2]>>(row["selection"].clone()).unwrap()
    {
        tr = tr.with_selection(EditorSelection::single(anchor, head));
    }
    if row["reveal"] == true {
        tr = tr.with_scroll_into_view();
    }
    tr
}

#[test]
fn batches_notify_once_with_each_sequential_snapshot_and_the_composed_delta() {
    for line in include_str!("fixtures/view_transaction_batch.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let reports = Arc::new(Mutex::new(Vec::new()));
        let log = reports.clone();
        let state = EditorState::with_extensions(
            row["raw"].as_str().unwrap(),
            update_listener(move |update| {
                assert!(update.input_steps.is_empty());
                log.lock().unwrap().push(report(update));
                Ok(())
            }),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        view.update_batch(
            row["proposals"].as_array().unwrap().iter().map(proposal),
            (),
        )
        .unwrap();
        assert_eq!(
            json!(*reports.lock().unwrap()),
            row["reports"],
            "{}",
            row["name"]
        );
        if row["name"] == "mixed endings and effects" {
            assert_eq!(view.take_scroll_target().unwrap().range.head(), 8);
        }
        assert_eq!(view.undo_depth(), 0);
    }
}

#[test]
fn a_single_update_reports_the_host_selection_and_direct_reports_have_no_steps() {
    let records = Arc::new(Mutex::new(Vec::new()));
    let seen = records.clone();
    let state = EditorState::with_extensions(
        "aab",
        update_listener(move |update| {
            assert!(update.input_steps.is_empty());
            seen.lock()
                .unwrap()
                .push(update.transactions.iter().map(step).collect::<Vec<_>>());
            Ok(())
        }),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    view.update(edit(1, 2, "字"), (), |_| {
        (Some(EditorSelection::single(4, 4)), ())
    })
    .unwrap();
    view.set_selection(EditorSelection::single(0, 0)).unwrap();
    let captured = records.lock().unwrap();
    assert_eq!(captured.len(), 2);
    assert_eq!(captured[0].len(), 1);
    assert_eq!(captured[0][0]["selection"], json!([4, 4]));
    assert_eq!(captured[0][0]["before"], "aab");
    assert_eq!(captured[0][0]["after"], "a字b");
    assert!(captured[1].is_empty());
}

fn edit(from: usize, to: usize, text: &str) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(from..to, text)).unwrap())
}

#[test]
fn a_rejected_later_step_leaves_history_view_and_listeners_untouched() {
    let count = Arc::new(Mutex::new(0));
    let seen = count.clone();
    let state = EditorState::with_extensions(
        "a😀\r\nz",
        update_listener(move |_| {
            *seen.lock().unwrap() += 1;
            Ok(())
        }),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let initial_revision = view.revision();
    let first = || edit(0, 0, "猫").with_scroll_into_view();
    assert_eq!(
        view.update_batch([first(), edit(1, 1, "?")], ()),
        Err(EditError::InvalidRange)
    );
    let mut seen_check = Vec::new();
    let error = view.update_batch_checked([first(), edit(0, 0, "?")], (), |state, _| {
        seen_check.push(state.text().as_str().to_owned());
        if seen_check.len() == 2 {
            Err(EditError::InvalidRange)
        } else {
            Ok(())
        }
    });
    assert_eq!(error, Err(EditError::InvalidRange));
    assert_eq!(seen_check, ["a😀\r\nz", "猫a😀\r\nz"]);
    assert_eq!(view.state().text().as_str(), "a😀\r\nz");
    assert_eq!(view.revision(), initial_revision);
    assert!(view.take_scroll_request().is_none());
    assert_eq!(view.undo_depth(), 0);
    assert_eq!(*count.lock().unwrap(), 0);
}

#[test]
fn later_batch_proposals_run_against_the_filtered_result_of_the_previous_step() {
    let snapshots = Arc::new(Mutex::new(Vec::new()));
    let calls = snapshots.clone();
    let state = EditorState::with_extensions(
        "a\r\nb",
        transaction_filter(move |state, transaction| {
            calls.lock().unwrap().push(state.text().as_str().to_owned());
            if transaction.user_event() == Some("input.rewrite") {
                return Ok(transaction.with_changes(ChangeSet::single(Change::new(0..0, "猫"))?));
            }
            Ok(transaction)
        }),
    )
    .unwrap();
    let mut view = EditorView::<()>::new(state);
    let proposals = [
        edit(0, 0, "x").with_user_event("input.rewrite"),
        edit(3, 3, "!"),
    ];
    view.update_batch_checked(proposals, (), |state, accepted| {
        if state.text().as_str() == "a\r\nb" {
            assert_eq!(accepted.changes().changes().next().unwrap().1, "猫");
        } else {
            assert_eq!(state.text().as_str(), "猫a\r\nb");
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(*snapshots.lock().unwrap(), ["a\r\nb", "猫a\r\nb"]);
    assert_eq!(view.state().text().as_str(), "猫!a\r\nb");
}

#[test]
fn batches_keep_ordinary_history_and_map_prior_effects_in_the_summary_only() {
    static MARK: LazyLock<StateEffectType<usize>> = LazyLock::new(|| {
        StateEffectType::with_mapping(|at: &usize, changes| {
            changes.map_pos(*at, Assoc::After, MapMode::Simple)
        })
    });
    let records = Arc::new(Mutex::new(Vec::new()));
    let seen = records.clone();
    let mut view = EditorView::<()>::new(
        EditorState::with_extensions(
            "a",
            update_listener(move |update| {
                if update.transactions.len() == 2 {
                    let raw = *update.transactions[0].transaction.effects()[0]
                        .get(&MARK)
                        .unwrap();
                    let mapped = *update.effects[0].get(&MARK).unwrap();
                    seen.lock().unwrap().push((raw, mapped));
                }
                Ok(())
            }),
        )
        .unwrap(),
    );
    let first = edit(0, 0, "λ").with_effects([MARK.of(2)]).with_time(100);
    let second = edit(0, 0, "猫").with_time(1000);
    view.update_batch([first, second], ()).unwrap();
    assert_eq!(*records.lock().unwrap(), [(2, 5)]);
    assert_eq!(view.state().text().as_str(), "猫λa");
    assert_eq!(view.undo_depth(), 2);
    assert_eq!(view.undo(), Some(()));
    assert_eq!(view.state().text().as_str(), "λa");
    assert_eq!(view.undo(), Some(()));
    assert_eq!(view.state().text().as_str(), "a");
}
