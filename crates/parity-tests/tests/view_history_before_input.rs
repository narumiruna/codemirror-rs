use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Precedence, READ_ONLY, Transaction,
    setup::{basic_setup, minimal_setup},
    view::{
        EditorView,
        events::{
            HistoryInput, HostEvent, history_before_input, host_event_handler, host_event_observer,
            run_host_event,
        },
        keymap::KeyPlatform,
        update_listener,
    },
};
use serde_json::{Value, json};

fn edit(record: bool) -> Transaction {
    Transaction::new(ChangeSet::single(Change::new(1..5, "猫")).unwrap())
        .with_add_to_history(record)
}

#[test]
fn installed_history_follows_routed_before_input_precedence_and_cancellation() {
    for line in include_str!("fixtures/view_history_before_input.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let log = Arc::new(Mutex::new(Vec::<String>::new()));
        let high = log.clone();
        let low = log.clone();
        let observer = log.clone();
        let listener = log.clone();
        let high_accepts = case["high"] == true;
        let installed = case["disabled"] != true;
        let mut extensions = vec![
            host_event_handler("beforeinput", move |_, input| {
                high.lock()
                    .unwrap()
                    .push(format!("high:{}", input.default_prevented()));
                Ok(high_accepts)
            })
            .with_precedence(Precedence::High),
            host_event_handler("beforeinput", move |_, input| {
                low.lock()
                    .unwrap()
                    .push(format!("low:{}", input.default_prevented()));
                Ok(false)
            })
            .with_precedence(Precedence::Low),
            host_event_observer("beforeinput", move |_, input| {
                observer
                    .lock()
                    .unwrap()
                    .push(format!("observer:{}", input.default_prevented()));
                Ok(())
            }),
            update_listener(move |update| {
                for step in update.transactions {
                    if let Some(event @ ("undo" | "redo")) = step.transaction.user_event() {
                        listener.lock().unwrap().push(event.to_owned());
                    }
                }
                Ok(())
            }),
            READ_ONLY.of(case["readonly"] == true),
        ];
        if installed {
            extensions.push(history_before_input());
        }
        let state = EditorState::with_extensions("a😀\nb", Extension::group(extensions)).unwrap();
        let mut view = EditorView::<()>::new(state);
        if case["change"] == true {
            view.update(edit(installed), (), |_| (None, ())).unwrap();
        }
        for (kind, expected) in case["input"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["steps"].as_array().unwrap())
        {
            let payload: &dyn std::any::Any = match kind.as_str().unwrap() {
                "historyUndo" => &HistoryInput::Undo,
                "historyRedo" => &HistoryInput::Redo,
                _ => &(),
            };
            let already_canceled = case["canceled"] == true;
            let mut event = HostEvent::new(
                "beforeinput",
                payload,
                case["noncancelable"] != true,
                already_canceled,
            );
            let mut fallback = false;
            // Chromium does not route an already-canceled DOM event. Hosts make
            // this choice before dispatching an observed native event.
            let accepted = !already_canceled
                && view.run_host_event(&mut event, |_| {
                    fallback = true;
                    false
                });
            let log = std::mem::take(&mut *log.lock().unwrap());
            assert_eq!(
                accepted,
                high_accepts
                    || log
                        .iter()
                        .any(|kind| matches!(kind.as_str(), "undo" | "redo")),
                "{}",
                case["name"]
            );
            assert_eq!(
                fallback,
                log.iter().any(|kind| kind == "low:false"),
                "{}",
                case["name"]
            );
            assert_eq!(
                json!({"prevented":event.default_prevented(), "doc":view.state().text().as_str(), "log":log,
                "undo":view.undo_depth(), "redo":view.redo_depth()}),
                *expected,
                "{}",
                case["name"]
            );
        }
    }
}

#[test]
fn state_only_dispatch_or_an_uninstalled_hook_does_not_replay_history() {
    let state = EditorState::with_extensions("a😀\nb", history_before_input()).unwrap();
    let mut event = HostEvent::new("beforeinput", &HistoryInput::Undo, true, false);
    assert!(run_host_event(&state, &mut event, |_| true));
    assert!(event.default_prevented());

    let mut view = EditorView::<()>::new(EditorState::new("a😀\nb"));
    view.update(edit(true), (), |_| (None, ())).unwrap();
    let mut event = HostEvent::new("beforeinput", &HistoryInput::Undo, true, false);
    assert!(!view.run_host_event(&mut event, |_| false));
    assert!(!event.default_prevented());
    assert_eq!(view.undo_depth(), 1);
    assert_eq!(view.state().text().as_str(), "a猫\nb");
}

#[test]
fn both_setup_presets_install_history_before_input() {
    let state = || EditorState::new("a😀\nb");
    for mut setup in [
        minimal_setup(state(), KeyPlatform::Other),
        basic_setup(state(), KeyPlatform::Other).unwrap(),
    ] {
        let view = setup.view_mut();
        view.update(edit(true), (), |_| (None, ())).unwrap();
        let mut event = HostEvent::new("beforeinput", &HistoryInput::Undo, true, false);
        assert!(view.run_host_event(&mut event, |_| panic!("history should handle the event")));
        assert!(event.default_prevented());
        assert_eq!(view.state().text().as_str(), "a😀\nb");
        assert_eq!(view.redo_depth(), 1);
    }
}
