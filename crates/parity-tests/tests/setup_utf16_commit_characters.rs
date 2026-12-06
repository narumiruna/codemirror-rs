use std::{cmp::Ordering, sync::Arc, time::Duration};

use codemirror_rs::{
    EditError, Transaction,
    autocomplete::{
        Snippet,
        utf16::{
            Completion, CompletionSession, CompletionSourceConfig, CompletionSourceResult,
            CompletionSourceSession, CompletionStatus, MatchMode, PickedCompletion,
            ReadyCompletionResult, completion_source, picked_completion,
        },
    },
    commands::bindings::CommandId,
    utf16::{
        EditorSelection, EditorState, Extension, SelectionRange, StateConfig, TextInput,
        TransactionFilterResult, TransactionSpec,
        command_keys::{
            CommandGeometry, CommandKeyDispatcher, CompletionCommitSession,
            commit_completion_character,
        },
        history::{HISTORY_FIELD, redo, undo},
        setup::{basic_setup, minimal_setup},
        snippet::active_snippet,
        view::{
            EditorView, TransactionStep, ViewUpdate,
            keymap::{KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
        },
    },
};
use serde_json::{Value, json};

const OPEN: Duration = Duration::from_millis(50);
const INPUT: Duration = Duration::from_millis(55);
const PAREN: u16 = b'(' as u16;

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn snapshot(state: &EditorState) -> Value {
    let doc = state.text().to_units();
    let byte = |pos| String::from_utf16(&doc[..pos]).unwrap().len();
    let ranges: Vec<_> = state
        .selection()
        .ranges()
        .iter()
        .map(|range| [byte(range.anchor()), byte(range.head())])
        .collect();
    json!([String::from_utf16(&doc).unwrap(), ranges])
}

fn trace(step: &TransactionStep) -> Option<Value> {
    let tr = step.transaction();
    if !tr.is_user_event("input") {
        return None;
    }
    let after = snapshot(&tr.state);
    Some(json!([
        tr.annotation(Transaction::user_event_annotation()),
        tr.annotation(picked_completion())
            .map(|item| String::from_utf16(&item.label).unwrap()),
        after[0],
        after[1],
    ]))
}

#[test]
fn replay_byte_browser_commit_fixture_with_lossless_sources() {
    for line in include_str!("fixtures/setup_commit_characters.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let doc = row["initial"][0].as_str().unwrap();
        let ranges: Vec<[usize; 2]> = serde_json::from_value(row["initial"][1].clone()).unwrap();
        let selection = EditorSelection::new(
            ranges
                .into_iter()
                .map(|[anchor, head]| {
                    let unit = |byte| doc[..byte].encode_utf16().count();
                    SelectionRange::new(unit(anchor), unit(head))
                })
                .collect(),
            0,
        )
        .unwrap();
        let mut item = PickedCompletion::from(&Completion::new(&units("méthode")));
        item.commit_characters = match mode {
            "source" => None,
            "item-overrides-source" => Some(vec![]),
            _ => Some(vec![units("("), units("😀")]),
        };
        let source = completion_source(Arc::new(move |_, pos, explicit| {
            Ok(explicit.then(|| CompletionSourceResult {
                from: pos - 2,
                to: None,
                options: Arc::new([Arc::new(item.clone())]),
                filter: true,
                commit_characters: vec![units("(")],
                valid_for: None,
            }))
        }));
        let setup = if mode == "minimal" {
            minimal_setup()
        } else {
            basic_setup()
        };
        let binding = if mode == "bound-key" {
            keymap_input(vec![KeyBinding::new("(", CommandId::SelectAll)])
        } else {
            Extension::default()
        };
        // Ordinary input has its own clock. Give it the fixture's time so
        // history can group it with the pick from the same host clock.
        let clock = StateConfig::default().with_transaction_filter(|_, mut plan| {
            if plan.is_user_event("input.type") {
                let time = Transaction::time_annotation();
                plan.annotations
                    .retain(|annotation| annotation.get(time).is_none());
                plan.annotations.push(time.of(INPUT.as_millis() as u64));
            }
            Ok(TransactionFilterResult::Transaction(plan))
        });
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Units(&units(doc)),
                selection,
                Extension::group([setup, source, binding, clock.into()]),
            )
            .unwrap(),
        );
        assert_eq!(snapshot(view.state()), row["initial"], "{mode}");
        let mut session = CompletionSourceSession::new(
            view.state(),
            CompletionSourceConfig {
                select_on_open: mode != "no-selection",
                ..Default::default()
            },
            |_, _| Ordering::Equal,
        )
        .unwrap();
        assert!(session.start_completion(Duration::ZERO));
        assert!(session.poll(OPEN).unwrap());

        let key = row["key"].as_str().unwrap();
        let mods = &row["modifiers"];
        let modifiers = KeyModifiers {
            control: mods["ctrlKey"] == true,
            meta: mods["metaKey"] == true,
            shift: mods["shiftKey"] == true,
            ..Default::default()
        };
        let platform = KeyPlatform::Linux;
        let mut traces = vec![];
        // The first update must remain observable on its own, even for a bound key.
        let pick = commit_completion_character(
            &mut view,
            CompletionCommitSession::Sources(&mut session),
            &units(key),
            modifiers,
            platform,
            OPEN,
        )
        .unwrap();
        if let Some(update) = &pick {
            assert_eq!(update.transactions().len(), 1);
            assert_eq!(
                update.transactions()[0]
                    .transaction()
                    .annotation(Transaction::time_annotation()),
                Some(&50)
            );
        }
        let mut observe = |update: ViewUpdate, now| {
            for step in update.transactions() {
                traces.extend(trace(step));
                session.update(step, now).unwrap();
                if step.transaction().is_user_event("input.complete") {
                    assert_eq!(session.status(), CompletionStatus::Inactive);
                }
            }
        };
        if let Some(update) = pick {
            observe(update, OPEN);
        }
        let routed = CommandKeyDispatcher::new(platform)
            .dispatch(
                &mut view,
                "editor",
                KeyEvent::new(key, modifiers),
                OPEN,
                CommandGeometry::default(),
            )
            .unwrap();
        assert_eq!(json!(routed.key.handled), row["handled"], "{mode}");
        if let Some(update) = routed.update {
            observe(update, OPEN);
        }
        assert_eq!(snapshot(view.state()), row["afterKey"], "{mode}");
        if row["typed"] == true && !routed.key.handled {
            let main = view.state().selection().main();
            let text = view.state().to_text(&units(key)).unwrap();
            observe(
                view.apply_input(main.from()..main.to(), &text, None)
                    .unwrap()
                    .unwrap(),
                INPUT,
            );
        }
        assert!(session.is_current(view.state()));
        assert_eq!(snapshot(view.state()), row["afterInput"], "{mode}");
        assert_eq!(json!(traces), row["traces"], "{mode}");
        let history = view.state().field(&HISTORY_FIELD).unwrap().unwrap();
        assert_eq!(
            json!([history.undo_depth(), history.redo_depth()]),
            row["history"],
            "{mode}"
        );
        for name in ["undone", "redone"] {
            let start = view.state().clone();
            let candidate = if name == "undone" {
                undo(&start)
            } else {
                redo(&start)
            };
            let end = candidate.unwrap().map(|candidate| {
                view.dispatch_prepared(candidate).unwrap();
                snapshot(view.state())
            });
            assert_eq!(json!(end), row[name], "{mode}: {name}");
        }
    }
}

#[test]
fn commit_uses_the_selected_ranked_source_and_exact_raw_key_for_native_snippet() {
    let mut view = make_view(basic_setup());
    let snippet = Arc::new(Snippet::parse("${1:a}${0}"));
    let item = |template| {
        Arc::new(PickedCompletion::from(&Completion {
            snippet: template,
            ..Completion::new(&[b'x' as u16])
        }))
    };
    let plain = [item(None)];
    let shared = [item(Some(&snippet))];
    let mut session = CompletionSession::new(true);
    session
        .publish(
            view.state(),
            &[
                ready_result(&plain, &[units("(")]),
                ready_result(&shared, &[vec![0xd800], units("q"), units("😀")]),
                ready_result(&shared, &[vec![0xfffd]]),
            ],
            MatchMode::Strict,
            |_, _| Ordering::Equal,
        )
        .unwrap();
    assert_eq!(session.rows().len(), 2); // Text and snippet differ; the shared snippet deduplicates.
    assert!(session.move_selection(true));
    let mut commit = |key: &[u16], platform, modifiers| {
        commit_completion_character(
            &mut view,
            CompletionCommitSession::Ready(&mut session),
            key,
            modifiers,
            platform,
            OPEN,
        )
        .unwrap()
    };
    for key in [
        &[][..],
        &[0xd83d, 0xde00],
        &[0xd83d],
        &[0xfffd],
        &[PAREN],
        &[u16::from(b'Q')],
    ] {
        assert!(commit(key, KeyPlatform::Linux, KeyModifiers::default()).is_none());
    }
    let altgr = KeyModifiers {
        control: true,
        alt: true,
        ..Default::default()
    };
    let raw = &[0xd800];
    assert!(commit(raw, KeyPlatform::Linux, altgr).is_none());
    assert!(
        commit(
            raw,
            KeyPlatform::Windows,
            KeyModifiers {
                meta: true,
                ..altgr
            }
        )
        .is_none()
    );
    let update = commit(raw, KeyPlatform::Windows, altgr).unwrap();
    let [step] = update.transactions() else {
        panic!("expected one snippet pick")
    };
    assert!(step.transaction().is_user_event("input.complete"));
    assert_eq!(
        step.transaction().annotation(picked_completion()),
        Some(shared[0].as_ref())
    );
    assert_eq!(view.state().text().to_units(), units("a"));
    assert_eq!(view.state().selection().main(), SelectionRange::new(0, 1));
    assert!(active_snippet(view.state()).unwrap().is_some());
    assert!(session.rows().is_empty());
}

fn ready_result<'a>(
    options: &'a [Arc<PickedCompletion>],
    keys: &'a [Vec<u16>],
) -> ReadyCompletionResult<'a> {
    ReadyCompletionResult {
        range: 0..1,
        options,
        filter: true,
        commit_characters: keys,
    }
}

fn make_view(extension: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&units("x")),
            EditorSelection::single(1, 1),
            extension,
        )
        .unwrap(),
    )
}

#[test]
fn commit_declines_disabled_and_stale_sources() {
    let source = completion_source(Arc::new(|_, _, _| {
        Ok(Some(CompletionSourceResult {
            from: 0,
            to: None,
            options: Arc::new([Arc::new(PickedCompletion::from(&Completion::new(&units(
                "xy",
            ))))]),
            filter: true,
            commit_characters: vec![units("(")],
            valid_for: None,
        }))
    }));
    let mut view = make_view(Extension::group([basic_setup(), source]));
    let mut session =
        CompletionSourceSession::new(view.state(), Default::default(), |_, _| Ordering::Equal)
            .unwrap();
    let commit = |view: &mut EditorView, session: &mut CompletionSourceSession| {
        commit_completion_character(
            view,
            CompletionCommitSession::Sources(session),
            &[PAREN],
            Default::default(),
            KeyPlatform::Linux,
            OPEN,
        )
        .unwrap()
    };
    assert!(session.start_completion(Duration::ZERO));
    assert!(session.poll(OPEN).unwrap());
    assert!(session.ready().is_some());
    assert!(session.start_completion(OPEN));
    assert!(session.ready().is_none());
    assert!(commit(&mut view, &mut session).is_none());
    assert!(session.poll(OPEN + OPEN).unwrap());
    assert!(session.ready().is_some());
    let start = view.state().clone();
    view.dispatch_prepared(
        start
            .prepare_transaction(&[TransactionSpec::default()])
            .unwrap(),
    )
    .unwrap();
    assert!(!session.is_current(view.state()));
    assert!(commit(&mut view, &mut session).is_none());
    assert_eq!(view.state().text().to_units(), units("x"));
}

#[test]
fn checked_commit_respects_read_only_and_transaction_hooks() {
    for mode in ["no-op", "error", "read-only"] {
        let config = StateConfig::default()
            .with_read_only(mode == "read-only")
            .with_transaction_filter(move |_, plan| {
                assert_ne!(mode, "read-only");
                assert!(plan.is_user_event("input.complete"));
                assert!(plan.annotation(picked_completion()).is_some());
                if mode == "error" {
                    Err(EditError::InvalidRange)
                } else {
                    Ok(TransactionFilterResult::Transaction(plan.reject_changes()?))
                }
            });
        let mut view = make_view(Extension::group([basic_setup(), config.into()]));
        let options = [Arc::new(PickedCompletion::from(&Completion::new(&units(
            "xy",
        ))))];
        let mut session = CompletionSession::new(true);
        session
            .publish(
                view.state(),
                &[ready_result(&options, &[units("(")])],
                MatchMode::Strict,
                |_, _| Ordering::Equal,
            )
            .unwrap();
        let result = commit_completion_character(
            &mut view,
            CompletionCommitSession::Ready(&mut session),
            &[PAREN],
            Default::default(),
            KeyPlatform::Linux,
            OPEN,
        );
        if mode == "no-op" {
            assert!(!result.unwrap().unwrap().doc_changed());
            assert!(session.rows().is_empty());
        } else {
            if mode == "error" {
                assert!(matches!(result, Err(EditError::InvalidRange)));
            } else {
                assert!(result.unwrap().is_none());
            }
            assert!(session.is_open_for(view.state()));
        }
        assert_eq!(view.state().text().to_units(), units("x"));
    }
}
