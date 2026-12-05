use std::{
    cmp::Ordering,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use codemirror_rs::autocomplete::utf16::{
    Completion, CompletionRequest, CompletionResultWithHooks, CompletionSourceConfig,
    CompletionSourceResult, CompletionSourceSession, CompletionStep, DEFAULT_INTERACTION_DELAY,
    DeferredCompletionSource, deferred_completion_source,
};
use codemirror_rs::utf16::{
    ChangeSpec, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
    TransactionChanges, TransactionSpec,
};
use codemirror_rs::view::utf16::{EditorView, TransactionStep};
use serde_json::{Value, json};

#[test]
fn stock_keyboard_delay_and_retention() {
    for coordinated in [true, false] {
        let mut rows = include_str!("fixtures/completion_keyboard_utf16.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .peekable();
        assert_eq!(
            rows.next().unwrap()["package"],
            "@codemirror/autocomplete@6.20.4"
        );
        while let Some(case) = rows.next() {
            let steps = std::iter::from_fn(|| rows.next_if(|row| row["at"].is_number()))
                .collect::<Vec<_>>();
            if coordinated || case["refresh"] != true {
                replay(&case, &steps, coordinated);
            }
        }
    }
}

fn replay(case: &Value, steps: &[Value], coordinated: bool) {
    let name = case["case"].as_str().unwrap();
    let delay = if case["delay"] == 75 {
        DEFAULT_INTERACTION_DELAY
    } else {
        Duration::from_millis(case["delay"].as_u64().unwrap())
    };
    let requests = Arc::new(Mutex::new(Vec::<CompletionRequest>::new()));
    let inbox = Arc::clone(&requests);
    let source = deferred_completion_source(DeferredCompletionSource::new(false, move |request| {
        inbox.lock().unwrap().push(request);
    }));
    let text = Text::from_lines(&[&[120, 0xd83d, 0xde00], &[0xdc00, 122]]).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(2, 2),
        Extension::group([
            StateConfig::default()
                .with_read_only(case["readOnly"] == true)
                .into(),
            source,
        ]),
    )
    .unwrap();
    let config = CompletionSourceConfig {
        typing_delay: Duration::from_millis(15),
        ..CompletionSourceConfig::default()
    };
    let time = Arc::new(AtomicU64::new(0));
    let mut session = if coordinated {
        let clock = Arc::clone(&time);
        CompletionSourceSession::new_with_deferred_sync(
            &state,
            config,
            |_, _| Ordering::Equal,
            Duration::from_millis(100),
            move || Duration::from_millis(clock.load(Relaxed)),
        )
    } else {
        CompletionSourceSession::new(&state, config, |_, _| Ordering::Equal)
    }
    .unwrap();
    let options = [
        [97, 0xd800].as_slice(),
        &[98, 0xdc00],
        &[99, 0xd83d, 0xde00],
    ]
    .into_iter()
    .map(|label| Arc::new((&Completion::new(label)).into()))
    .collect::<Vec<_>>()
    .into();
    let refresh = case["refresh"] == true;
    let mut next = 0;
    let mut view = EditorView::new(state);
    for row in steps {
        let at = row["at"].as_u64().unwrap();
        time.store(at, Relaxed);
        let now = Duration::from_millis(at);
        while let Some(due) = session.deadline().filter(|due| *due <= now) {
            assert!(session.poll(due).unwrap());
        }
        let action = row["action"].as_str().unwrap();
        let did = match action {
            "start" => Some(session.start_completion(now)),
            "close" => Some(session.close_completion()),
            "next" => {
                Some(session.move_keyboard_selection(true, CompletionStep::Option, now, delay))
            }
            "pageBack" => {
                Some(session.move_keyboard_selection(false, CompletionStep::Page(0), now, delay))
            }
            "accept" => {
                let prepared = session
                    .keyboard_ready(now, delay)
                    .and_then(|ready| ready.accept_selected(view.state()).unwrap());
                match prepared {
                    Some(prepared) => {
                        let step = TransactionStep::apply(prepared).unwrap();
                        session.update(&step, now).unwrap();
                        view.update(vec![step]).unwrap();
                        Some(true)
                    }
                    None => Some(false),
                }
            }
            "type" => {
                let state = view.state();
                let pos = state.selection().main().head();
                let spec = TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: pos..pos,
                        insert: TextInput::Units(&[0xd801]),
                    }])),
                    selection: Some(&EditorSelection::single(pos + 1, pos + 1)),
                    user_event: Some("input.type"),
                    ..TransactionSpec::default()
                };
                let step =
                    TransactionStep::apply(state.prepare_transaction(&[spec]).unwrap()).unwrap();
                session.update(&step, now).unwrap();
                view.update(vec![step]).unwrap();
                None
            }
            "reply" => {
                let request = requests.lock().unwrap()[next].clone();
                next += 1;
                let result = CompletionSourceResult {
                    from: 1,
                    to: None,
                    options: Arc::clone(&options),
                    filter: false,
                    commit_characters: Vec::new(),
                    valid_for: Some(Arc::new(move |_, _, _| !refresh)),
                };
                if coordinated {
                    assert!(session.resolve(&request, Ok(Some(result))).unwrap());
                } else {
                    assert!(
                        session
                            .resolve_with_hooks_at(
                                &request,
                                Ok(Some(Arc::new(CompletionResultWithHooks::from(result)))),
                                now
                            )
                            .unwrap()
                    );
                }
                None
            }
            "poll" => None,
            _ => panic!("unexpected action {action}"),
        };
        let context = format!("{name}, {at} {action}, coordinated {coordinated}");
        assert_eq!(json!(did), row["did"], "{context}");
        assert_eq!(
            json!(view.state().text().to_units()),
            row["doc"],
            "{context}"
        );
        assert_eq!(
            json!(view.state().selection().main().head()),
            row["head"],
            "{context}"
        );
        let ready = session.ready();
        assert_eq!(ready.is_some(), row["mode"] == "open", "{context}");
        assert_eq!(
            json!(ready.and_then(|ready| ready.selected_index())),
            row["selection"],
            "{context}"
        );
        let rows = ready
            .into_iter()
            .flat_map(|ready| ready.rows())
            .map(|row| &row.item.label)
            .collect::<Vec<_>>();
        assert_eq!(json!(rows), row["rows"], "{context}");
        assert_eq!(
            session.keyboard_ready(now, delay).is_some(),
            row["mode"] == "open"
                && row["timestamp"]
                    .as_u64()
                    .is_some_and(|shown| now - Duration::from_millis(shown) >= delay),
            "{context}"
        );
        if let Some(ready) = ready
            && case["readOnly"] != true
        {
            assert!(
                ready.accept_selected(view.state()).unwrap().is_some(),
                "untimed ready pick: {context}"
            );
        }
    }
}
