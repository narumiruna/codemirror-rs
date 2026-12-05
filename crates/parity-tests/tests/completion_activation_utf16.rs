use std::{
    cmp::Ordering,
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    ConfigurationError, EditError, Transaction,
    autocomplete::utf16::{
        Completion, CompletionSource, CompletionSourceConfig, CompletionSourceResult,
        CompletionSourceSession, CompletionStatus, PickedCompletion, activate_on_completion,
        completion_source, picked_completion,
    },
    utf16::{
        CandidateFilterResult, ChangePermission, Compartment, EditorSelection, EditorState,
        Extension, StateConfig, Text, TextInput, TransactionSpec, view::EditorView,
    },
};
use serde_json::{Value, json};

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn doc(state: &EditorState) -> Vec<u16> {
    state.slice_doc(0..state.text().len()).unwrap()
}

fn status(session: &CompletionSourceSession) -> Value {
    let status = match session.status() {
        CompletionStatus::Inactive => Value::Null,
        CompletionStatus::Pending => json!("pending"),
        CompletionStatus::Active => json!("active"),
    };
    let rows: Vec<_> = session
        .ready()
        .into_iter()
        .flat_map(|ready| ready.rows())
        .map(|row| &row.item.label)
        .collect();
    json!({"status": status, "due": session.deadline().map(|t| t.as_millis()), "rows": rows})
}

#[test]
fn actual_utf16_picks_follow_the_pinned_reactivation_policy() {
    let mut rows =
        include_str!("../../autocomplete/tests/fixtures/completion_activation_utf16.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "@codemirror/autocomplete")
        .unwrap();
    assert_eq!(header["integrity"], pin["integrity"]);
    assert_eq!(
        header["package"],
        format!(
            "@codemirror/autocomplete@{}",
            pin["version"].as_str().unwrap()
        )
    );
    let lines: Vec<_> = header["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(units)
        .collect();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let pos = usize::try_from(header["pos"].as_u64().unwrap()).unwrap();
    let label = units(&header["label"]);
    let detail = units(&header["detail"]);
    let insert = units(&header["insert"]);
    let first: Arc<[Arc<PickedCompletion>]> = Arc::new([Arc::new(
        (&Completion {
            detail: Some(&detail),
            insert: Some(&insert),
            commit_characters: Some(&[vec![0xd800]]),
            ..Completion::new(&label)
        })
            .into(),
    )]);
    let next: Arc<[Arc<PickedCompletion>]> =
        Arc::new([Arc::new((&Completion::new(&units(&header["next"]))).into())]);

    for row in rows {
        let scenario = row["scenario"].as_str().unwrap();
        let trace = Arc::new(Mutex::new((0, Vec::<Value>::new())));
        let source: CompletionSource = {
            let trace = trace.clone();
            let (first, next) = (first.clone(), next.clone());
            Arc::new(move |state, pos, explicit| {
                let (now, calls) = &mut *trace.lock().unwrap();
                calls
                    .push(json!({"at": *now, "pos": pos, "explicit": explicit, "doc": doc(state)}));
                Ok(Some(CompletionSourceResult {
                    from: pos,
                    to: None,
                    options: if calls.len() == 1 {
                        first.clone()
                    } else {
                        next.clone()
                    },
                    filter: false,
                    commit_characters: Vec::new(),
                    valid_for: None,
                }))
            })
        };
        let slot = Compartment::new();
        let accept = activate_on_completion({
            let (label, detail) = (label.clone(), detail.clone());
            move |item| {
                item.label == label
                    && item.detail.as_ref() == Some(&detail)
                    && item.commit_characters.as_deref() == Some(&[vec![0xd800]])
            }
        });
        let policy = if matches!(scenario, "deny" | "reconfigure on pick") {
            activate_on_completion(|_| false)
        } else {
            accept.clone()
        };
        let mut config = StateConfig::default();
        if scenario == "stripped edit" {
            config = config.with_change_filter(|_, _| ChangePermission::Reject);
        }
        // Rewrite the accepted pick, not the source's option or the proposal.
        let kind = scenario.to_owned();
        let reconfigure = slot.reconfigure(accept);
        let config = config.with_candidate_filter(move |candidate| {
            let mut plan = candidate.plan().clone();
            if !plan.is_user_event("input.complete") {
                return Ok(CandidateFilterResult::Keep);
            }
            match kind.as_str() {
                "stripped annotation" => plan
                    .annotations
                    .retain(|a| a.get(picked_completion()).is_none()),
                "reconfigure on pick" => plan.effects.push(reconfigure.clone()),
                "pick subtype" | "other event" => {
                    let event = Transaction::user_event_annotation();
                    plan.annotations.retain(|a| a.get(event).is_none());
                    plan.annotations.push(event.of(if kind == "pick subtype" {
                        "input.complete.followup".into()
                    } else {
                        "input.paste".into()
                    }));
                }
                _ => return Ok(CandidateFilterResult::Keep),
            }
            Ok(CandidateFilterResult::Replace(plan))
        });
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(pos, pos),
            Extension::group([config.into(), slot.of(policy), completion_source(source)]),
        )
        .unwrap();
        let mut view = EditorView::new(state.clone());
        let mut session = CompletionSourceSession::new(
            &state,
            CompletionSourceConfig {
                activate_on_typing: false,
                typing_delay: Duration::from_millis(113),
                ..CompletionSourceConfig::default()
            },
            |_, _| Ordering::Equal,
        )
        .unwrap();
        assert!(session.start_completion(Duration::ZERO));
        assert_eq!(session.deadline(), Some(Duration::from_millis(50)));
        trace.lock().unwrap().0 = 50;
        assert!(session.poll(Duration::from_millis(50)).unwrap());
        let pick = session
            .ready()
            .unwrap()
            .accept_selected(&state)
            .unwrap()
            .unwrap();
        let result = view.dispatch_prepared(pick).unwrap();
        trace.lock().unwrap().0 = 61;
        let step = &result.transactions()[0];
        session.update(step, Duration::from_millis(61)).unwrap();
        let accepted = step.transaction();
        let mut after = status(&session);
        after["changed"] = json!(accepted.doc_changed());
        after["event"] = json!(accepted.annotation(Transaction::user_event_annotation()));
        after["picked"] = json!(
            accepted
                .annotation(picked_completion())
                .map(|pick| &pick.label)
        );
        after["pos"] = json!(view.state().selection().main().head());
        after["doc"] = json!(doc(view.state()));
        assert_eq!(after, row["after"], "{scenario}");
        assert!(!session.poll(Duration::from_millis(173)).unwrap());
        assert_eq!(status(&session), row["beforeDeadline"], "{scenario}");
        trace.lock().unwrap().0 = 174;
        session.poll(Duration::from_millis(174)).unwrap();
        assert_eq!(status(&session), row["final"], "{scenario}");
        assert_eq!(json!(trace.lock().unwrap().1), row["calls"], "{scenario}");
    }
}

#[test]
fn distinct_activation_policies_are_not_silently_combined() {
    let predicate = activate_on_completion(|_| true);
    let state = |extension| {
        EditorState::new_with_extensions(
            TextInput::Units(&[]),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap()
    };
    let session = |state: &EditorState| {
        CompletionSourceSession::new(state, CompletionSourceConfig::default(), |_, _| {
            Ordering::Equal
        })
    };
    assert!(
        session(&state(Extension::group([
            predicate.clone(),
            predicate.clone()
        ])))
        .is_ok()
    );
    assert!(matches!(
        session(&state(Extension::group([
            predicate.clone(),
            activate_on_completion(|_| false)
        ]))),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
    let slot = Compartment::new();
    let mut view = EditorView::new(state(Extension::group([
        predicate.clone(),
        slot.of(predicate),
        completion_source(Arc::new(|_, _, _| Ok(None))),
    ])));
    let mut session = session(view.state()).unwrap();
    assert!(session.start_completion(Duration::ZERO));
    let update = view
        .dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(activate_on_completion(|_| false))],
            ..Default::default()
        }])
        .unwrap();
    assert_eq!(
        session.update(&update.transactions()[0], Duration::ZERO),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    );
    assert!(!session.start_completion(Duration::ZERO));
    assert!(session.deadline().is_none());
    let update = view
        .dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(Extension::default())],
            ..Default::default()
        }])
        .unwrap();
    session
        .update(&update.transactions()[0], Duration::ZERO)
        .unwrap();
    assert!(session.start_completion(Duration::ZERO));
}
