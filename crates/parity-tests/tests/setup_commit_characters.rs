use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use codemirror_rs::{
    Change, ChangeSet, EditError, EditorSelection, EditorState, Extension, READ_ONLY,
    SelectionRange, StateField, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionSession, CompletionStatus, SourceId,
        SourceResult, picked_completion,
    },
    commands::bindings::CommandId,
    setup::{
        SetupCommand, SetupCompletion, SetupEditor, SetupKeyContext, SetupKeyResult, basic_setup,
        minimal_setup, setup_keymap,
    },
    transaction_filter,
    view::keymap::{KeyBinding, KeyEvent, KeyModifiers, KeyPlatform},
};
use serde_json::{Value, json};

const NOW: Duration = Duration::from_millis(50);
const LABEL: &str = "méthode";

fn snapshot(text: &str, selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| [range.anchor(), range.head()])
        .collect();
    json!([text, ranges])
}

fn editor_snapshot(editor: &SetupEditor<u8>) -> Value {
    let state = editor.view().state();
    snapshot(state.text().as_str(), state.selection())
}

fn session(state: &EditorState, mode: &str) -> CompletionSession {
    let mut item = CompletionItem::new(LABEL);
    item.commit_characters = match mode {
        "source" => None,
        "item-overrides-source" => Some(vec![]),
        _ => Some(vec!['(', '😀']),
    };
    let mut result = SourceResult::new(5, vec![item]);
    result.commit_characters = vec!['('];
    let mut session = CompletionSession::new(state, CompletionConfig::default(), [SourceId(1)]);
    session.start(true, Duration::ZERO);
    let [query] = session.take_queries(NOW).try_into().unwrap();
    assert!(session.finish_query(&query, Some(result), NOW).unwrap());
    assert!(session.accept_selected(NOW).unwrap().is_none());
    if mode == "no-selection" {
        assert!(session.set_selected_completion(None).unwrap());
    }
    session
}

fn key(
    editor: &mut SetupEditor<u8>,
    session: &mut CompletionSession,
    event: KeyEvent<'_>,
    scope: &str,
) -> Result<SetupKeyResult<u8>, EditError> {
    editor.key_event_with(
        event,
        NOW,
        42,
        SetupKeyContext {
            scope,
            completion: Some(SetupCompletion {
                session,
                visible_options: 1,
            }),
            ..SetupKeyContext::default()
        },
    )
}

fn selection(pairs: &Value) -> EditorSelection {
    let ranges = pairs
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| {
            let byte = |index: usize| usize::try_from(pair[index].as_u64().unwrap()).unwrap();
            SelectionRange::new(byte(0), byte(1))
        })
        .collect();
    EditorSelection::new(ranges, 0).unwrap()
}

#[test]
fn commit_character_replays_with_preset_bracket_input_keys_and_history() {
    for row in include_str!("fixtures/setup_commit_characters.jsonl").lines() {
        let expected: Value = serde_json::from_str(row).unwrap();
        let mode = expected["mode"].as_str().unwrap();
        let source = expected["initial"][0].as_str().unwrap();
        let traces = Arc::new(Mutex::new(Vec::new()));
        let field = StateField::new(|_| Ok(()), {
            let traces = traces.clone();
            move |_, update| {
                let tr = update.transaction();
                if tr.is_user_event("input") {
                    let state = update.state();
                    let end = snapshot(state.text().as_str(), state.selection());
                    traces.lock().unwrap().push(json!([
                        tr.user_event(),
                        tr.annotation(picked_completion()).map(|item| &item.label),
                        end[0],
                        end[1],
                    ]));
                }
                Ok(())
            }
        });
        let binding = if mode == "bound-key" {
            setup_keymap(vec![KeyBinding::new(
                "(",
                SetupCommand::Editor(CommandId::SelectAll),
            )])
        } else {
            Extension::default()
        };
        let initial = selection(&expected["initial"][1]);
        let state =
            EditorState::with_extensions(source, Extension::group([binding, field.extension()]))
                .unwrap();
        let mut editor = if mode == "minimal" {
            minimal_setup(state, KeyPlatform::Linux)
        } else {
            basic_setup(state, KeyPlatform::Linux).unwrap()
        };
        editor.view_mut().set_selection(initial).unwrap();
        let mut session = session(editor.view().state(), mode);
        let name = expected["key"].as_str().unwrap();
        let modifiers = &expected["modifiers"];
        let event = KeyEvent::new(
            name,
            KeyModifiers {
                control: modifiers["ctrlKey"] == true,
                meta: modifiers["metaKey"] == true,
                shift: modifiers["shiftKey"] == true,
                ..Default::default()
            },
        );
        let result = key(&mut editor, &mut session, event, "editor").unwrap();
        assert_eq!(json!(result.key.handled), expected["handled"], "{mode}");
        assert_eq!(editor_snapshot(&editor), expected["afterKey"], "{mode}");
        let picked = expected["traces"][0][0] == "input.complete";
        assert_eq!(result.metadata, picked.then_some(42), "{mode}");
        if picked {
            assert_eq!(session.state().text(), editor.view().state().text());
            assert_eq!(session.status(), CompletionStatus::Inactive);
        }
        if expected["typed"] == true && !result.key.handled {
            assert!(
                editor
                    .insert_text(name, NOW + Duration::from_millis(5), 42)
                    .unwrap()
            );
        }
        assert_eq!(editor_snapshot(&editor), expected["afterInput"], "{mode}");
        assert_eq!(json!(*traces.lock().unwrap()), expected["traces"], "{mode}");
        let view = editor.view();
        assert_eq!(
            json!([view.undo_depth(), view.redo_depth()]),
            expected["history"],
            "{mode}"
        );
        let undone = editor.view_mut().undo().map(|metadata| {
            assert_eq!(metadata, 42);
            editor_snapshot(&editor)
        });
        assert_eq!(json!(undone), expected["undone"], "{mode}");
        let redone = editor.view_mut().redo().map(|_| editor_snapshot(&editor));
        assert_eq!(json!(redone), expected["redone"], "{mode}");
    }
}

fn start(extension: Extension) -> SetupEditor<u8> {
    let state =
        EditorState::create("😀 mé", Some(EditorSelection::single(8, 8)), extension).unwrap();
    basic_setup(state, KeyPlatform::Linux).unwrap()
}

#[test]
fn read_only_commit_applies_the_pick_without_inserting_the_character() {
    let mut editor = start(READ_ONLY.of(true));
    let mut session = session(editor.view().state(), "read-only");
    key(
        &mut editor,
        &mut session,
        KeyEvent::new("(", Default::default()),
        "editor",
    )
    .unwrap();
    assert_eq!(editor.view().state().text().as_str(), "😀 méthode");
}

#[test]
fn commit_character_respects_stale_snapshots_and_setup_removal() {
    for mode in [
        "read-only",
        "stale-text",
        "stale-selection",
        "removed",
        "panel",
    ] {
        let mut editor = start(Extension::default());
        let mut session = session(editor.view().state(), mode);
        match mode {
            "read-only" => {
                let tr = Transaction::default().with_effects([READ_ONLY.of(true).append()]);
                editor.view_mut().update(tr, 0, |_| (None, 0)).unwrap();
                assert!(editor.view().state().read_only());
                assert!(!session.state().read_only());
            }
            "stale-text" => {
                let tr = Transaction::new(ChangeSet::single(Change::new(5..8, "abc")).unwrap());
                editor.view_mut().update(tr, 0, |_| (None, 0)).unwrap();
            }
            "stale-selection" => {
                editor
                    .view_mut()
                    .set_selection(EditorSelection::single(5, 5))
                    .unwrap();
            }
            "removed" => {
                let state = EditorState::create(
                    "😀 mé",
                    Some(EditorSelection::single(8, 8)),
                    Extension::default(),
                )
                .unwrap();
                editor.view_mut().set_state(state);
            }
            _ => {}
        }
        let before = editor_snapshot(&editor);
        let depth = editor.view().undo_depth();
        let result = key(
            &mut editor,
            &mut session,
            KeyEvent::new("(", KeyModifiers::default()),
            if mode == "panel" {
                "search-panel"
            } else {
                "editor"
            },
        )
        .unwrap();
        assert!(!result.key.handled && result.metadata.is_none(), "{mode}");
        assert_eq!(editor_snapshot(&editor), before, "{mode}");
        assert_eq!(editor.view().undo_depth(), depth, "{mode}");
    }
}

#[test]
fn commit_character_forwards_only_the_resolved_successful_edit() {
    for mode in ["accept", "rewrite", "reject"] {
        let filter_calls = Arc::new(AtomicUsize::new(0));
        let filter = transaction_filter({
            let filter_calls = filter_calls.clone();
            move |_, tr| {
                if !tr.is_user_event("input.complete") {
                    return Ok(tr);
                }
                filter_calls.fetch_add(1, Ordering::SeqCst);
                match mode {
                    "reject" => Err(EditError::InvalidRange),
                    "rewrite" => Ok(tr
                        .with_changes(ChangeSet::single(Change::new(5..8, "mé!"))?)
                        .with_selection(EditorSelection::single(9, 9))),
                    _ => Ok(tr),
                }
            }
        });
        let mut editor = start(filter);
        let mut session =
            session(editor.view().state(), mode).with_activate_on_completion(move |item| {
                assert_eq!(mode, "accept");
                assert_eq!(item.label, LABEL);
                true
            });
        let result = key(
            &mut editor,
            &mut session,
            KeyEvent::new("(", KeyModifiers::default()),
            "editor",
        );
        assert_eq!(filter_calls.load(Ordering::SeqCst), 1);
        let (text, status) = match mode {
            "reject" => {
                assert!(matches!(result, Err(EditError::InvalidRange)));
                ("😀 mé", CompletionStatus::Active)
            }
            mode => {
                let result = result.unwrap();
                assert!(!result.key.handled && result.metadata == Some(42));
                if mode == "rewrite" {
                    ("😀 mé!", CompletionStatus::Inactive)
                } else {
                    ("😀 méthode", CompletionStatus::Pending)
                }
            }
        };
        assert_eq!(editor.view().state().text().as_str(), text);
        assert_eq!(editor.view().undo_depth(), usize::from(mode != "reject"));
        assert_eq!(session.state().text(), editor.view().state().text());
        assert_eq!(
            session.state().selection(),
            editor.view().state().selection()
        );
        assert_eq!(session.status(), status);
    }
}
