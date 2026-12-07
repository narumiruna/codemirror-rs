use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use codemirror_rs::{
    Transaction,
    autocomplete::utf16::{
        Completion, CompletionSourceResult, CompletionStatus, PickedCompletion, ViewCompletions,
        autocompletion_with, completion_source, picked_completion,
    },
    utf16::{
        CandidateFilterResult, ChangeSet, Compartment, EditorSelection, EditorState, Extension,
        StateConfig, Text, TextInput, TransactionPlan, TransactionSpec,
        command_keys::{CommandKeyDispatcher, CommandKeyResult},
        setup::{basic_setup, minimal_setup},
        view::{
            EditorView,
            keymap::{KeyEvent, KeyModifiers, KeyPlatform},
        },
    },
};
use serde_json::{Value, json};

#[test]
fn installed_driver_follows_pinned_setup_without_manual_step_forwarding() {
    let rows: Vec<Value> = include_str!("fixtures/setup_view_completions.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    for rows in rows.chunk_by(|a, b| a["scenario"] == b["scenario"]) {
        let scenario = rows[0]["scenario"].as_str().unwrap();
        let time = Arc::new(AtomicU64::new(0));
        let clock = time.clone();
        let setup = Compartment::new();
        let installed = if scenario == "minimal" {
            minimal_setup()
        } else {
            Extension::group([
                autocompletion_with(
                    Default::default(),
                    move || Duration::from_millis(clock.load(Relaxed)),
                    |a, b| a.sort_key().cmp(b.sort_key()),
                ),
                if matches!(scenario, "standalone" | "keys-off") {
                    Extension::default()
                } else {
                    basic_setup()
                },
            ])
        };
        let mut extensions = vec![setup.of(installed)];
        let calls = Arc::new(Mutex::new(Vec::new()));
        use codemirror_rs::autocomplete::utf16::CompletionInteraction;
        if scenario.ends_with("keys-off") {
            for enabled in [true, false] {
                extensions.push(
                    CompletionInteraction {
                        default_keymap: Some(enabled),
                        ..Default::default()
                    }
                    .extension(),
                );
            }
        }
        if scenario == "blur-off" {
            for enabled in [false, true] {
                extensions.push(
                    CompletionInteraction {
                        close_on_blur: Some(enabled),
                        ..Default::default()
                    }
                    .extension(),
                );
            }
        }
        if scenario == "instant" {
            extensions.push(
                CompletionInteraction {
                    interaction_delay: Some(Duration::ZERO),
                    ..Default::default()
                }
                .extension(),
            );
        }
        if scenario != "no-source" {
            let calls = calls.clone();
            extensions.push(completion_source(Arc::new(move |_, pos, explicit| {
                calls.lock().unwrap().push(json!([pos, explicit]));
                Ok(Some(CompletionSourceResult {
                    from: pos - 1,
                    to: None,
                    filter: false,
                    options: ["alpha", "alpine"]
                        .iter()
                        .map(|s| {
                            Arc::new(PickedCompletion::from(&Completion::new(
                                &s.encode_utf16().collect::<Vec<_>>(),
                            )))
                        })
                        .collect(),
                    commit_characters: vec![vec![46]],
                    valid_for: None,
                }))
            })));
        }
        if matches!(scenario, "filtered" | "blur-filter") {
            let block_start = scenario == "filtered";
            extensions.push(
                StateConfig::default()
                    .with_candidate_filter(move |candidate| {
                        if !candidate.plan().effects.iter().any(|effect| {
                            codemirror_rs::autocomplete::utf16::completion_active_request(effect)
                                == Some(block_start)
                        }) {
                            return Ok(CandidateFilterResult::Keep);
                        }
                        Ok(CandidateFilterResult::Replace(TransactionPlan::new(
                            ChangeSet::of(candidate.start().text().len(), [])?,
                        )))
                    })
                    .into(),
            );
        }
        let state = EditorState::new_with_extensions(
            TextInput::Units(&[97]),
            EditorSelection::single(1, 1),
            Extension::group(extensions),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
        let mut picks = Vec::new();
        for row in rows {
            let event = row["event"].as_str().unwrap();
            let now = row["now"].as_u64().unwrap();
            time.store(now, Relaxed);
            let mut send = |view: &mut EditorView, key, ctrl| -> CommandKeyResult {
                keys.dispatch(
                    view,
                    "editor",
                    KeyEvent::new(
                        key,
                        KeyModifiers {
                            control: ctrl,
                            ..Default::default()
                        },
                    ),
                    Duration::from_millis(now),
                    Default::default(),
                )
                .unwrap()
            };
            let handled = match event {
                "created" => None,
                "start" | "next" => {
                    let start = event == "start";
                    let result = send(&mut view, if start { " " } else { "ArrowDown" }, start);
                    assert!(result.host_action.is_none());
                    Some(result.key.handled)
                }
                "blur-popup" | "blur-away" => {
                    use codemirror_rs::{
                        autocomplete::utf16::CompletionFocus, utf16::view::events::HostEvent,
                    };
                    let to = if event == "blur-popup" {
                        CompletionFocus::Popup
                    } else {
                        CompletionFocus::Outside
                    };
                    view.run_host_event(&mut HostEvent::new("blur", &to, false, false), |_| false);
                    None
                }
                "wake" => {
                    ViewCompletions::poll(&mut view).unwrap();
                    None
                }
                "type" | "insert" => {
                    let at = view.state().selection().main().head();
                    let unit = if event == "type" { 120 } else { 46 };
                    view.apply_input(at..at, &Text::from_lines(&[&[unit]]).unwrap(), None)
                        .unwrap();
                    None
                }
                "remove" => {
                    view.dispatch(&[TransactionSpec {
                        effects: &[setup.reconfigure(minimal_setup())],
                        ..Default::default()
                    }])
                    .unwrap();
                    None
                }
                "commit" => {
                    let result = send(&mut view, ".", false);
                    assert!(!result.key.handled && result.update.is_none());
                    let update = result.commit_update.unwrap();
                    let tr = update.transactions()[0].transaction();
                    let item = tr.annotation(picked_completion()).unwrap();
                    picks.push(json!([
                        tr.annotation(Transaction::user_event_annotation()),
                        String::from_utf16(&item.label).unwrap()
                    ]));
                    None
                }
                _ => unreachable!("{event}"),
            };
            let driver = ViewCompletions::get(&view);
            if let Some(driver) = driver {
                assert!(driver.session.is_current(view.state()));
            }
            let status = match driver.map(|d| d.session.status()) {
                Some(CompletionStatus::Pending) => Some("pending"),
                Some(CompletionStatus::Active) => Some("active"),
                _ => None,
            };
            let ready = driver.and_then(|d| d.session.ready());
            let labels: Vec<_> = ready
                .into_iter()
                .flat_map(|s| s.rows())
                .map(|r| String::from_utf16(&r.item.label).unwrap())
                .collect();
            let actual = json!({"scenario":scenario,"event":event,"now":now,"handled":handled,"status":status,"labels":labels,"selected":ready.and_then(|s| s.selected_index()),"doc":String::from_utf16(&view.state().text().to_units()).unwrap(),"head":view.state().selection().main().head(),"calls":*calls.lock().unwrap(),"picks":picks});
            assert_eq!(actual, *row, "{scenario}/{event}");
        }
    }
}
