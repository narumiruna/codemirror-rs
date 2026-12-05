use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    Assoc, EditError, Precedence, Transaction,
    autocomplete::AutocompleteCommand::DeleteBracketPair,
    commands::bindings::CommandId::*,
    setup::SetupCommand::{self, *},
    utf16::{
        CandidateFilterResult, Compartment, EditorSelection, EditorState, Extension, StateConfig,
        Text, TextInput, TransactionSpec,
        command_keys::{CommandGeometry, CommandKeyDispatcher, CommandKeyError},
        history::HISTORY_FIELD,
        language::{code_folding, fold_effect, fold_service, folded_ranges},
        setup::{basic_setup, minimal_setup},
        view::{
            EditorView,
            events::{HistoryInput, HostEvent},
            keymap::{KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
        },
    },
};
use serde_json::{Value, json};

const PAIR: SetupCommand = Completion(DeleteBracketPair);

fn snapshot(state: &EditorState) -> Value {
    let ranges: Vec<_> = state
        .selection()
        .ranges()
        .iter()
        .map(|range| {
            json!([
                range.anchor(),
                range.head(),
                match range.assoc() {
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                    None => 0,
                },
                range.bidi_level(),
                range.goal_column(),
            ])
        })
        .collect();
    let folds: Vec<_> = folded_ranges(state)
        .iter(0)
        .map(|fold| [fold.from, fold.to])
        .collect();
    let history = state.field(&HISTORY_FIELD).unwrap().unwrap();
    json!({"lines": state.text().to_lines(), "main": state.selection().main_index(),
        "ranges": ranges, "history": [history.undo_depth(), history.redo_depth()], "folds": folds})
}

fn pos(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn event<'a>(key: &'a str, code: u16, flags: &str, platform: KeyPlatform) -> KeyEvent<'a> {
    KeyEvent::from_legacy_key_code(
        Some(key),
        code,
        KeyModifiers {
            alt: flags.contains('a'),
            control: flags.contains('c'),
            meta: flags.contains('m'),
            shift: flags.contains('s'),
        },
        platform,
    )
}

#[test]
fn basic_keys_match_pinned_scope_dispatch_on_linux_and_mac() {
    for row in include_str!("fixtures/utf16_basic_setup_keys.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let platform = match row["platform"].as_str().unwrap() {
            "linux" => KeyPlatform::Linux,
            "mac" => KeyPlatform::Mac,
            other => panic!("unknown platform {other}"),
        };
        let name = row["name"].as_str().unwrap();
        let initial = &row["initial"];
        let lines: Vec<Vec<u16>> = serde_json::from_value(initial["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let selection = EditorSelection::new(
            initial["ranges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|range| {
                    EditorSelection::cursor(
                        pos(&range[0]),
                        Some(Assoc::Before),
                        Some(2),
                        Some(19.5),
                    )
                })
                .collect(),
            pos(&initial["main"]),
        )
        .unwrap();
        let mut extensions = if name.starts_with("minimal-") {
            vec![minimal_setup()]
        } else {
            vec![basic_setup(), basic_setup()]
        };
        let probes = Arc::new(Mutex::new(Vec::new()));
        if matches!(
            name,
            "folds" | "fold-higher" | "duplicate-decline" | "minimal-fold"
        ) {
            let decline = name == "duplicate-decline";
            extensions.push(fold_service({
                let probes = probes.clone();
                move |state, range| {
                    probes.lock().unwrap().push([range.start, range.end]);
                    if decline {
                        return None;
                    }
                    [1, 4].into_iter().find_map(|n| {
                        (range == state.text().line(n).unwrap().range)
                            .then(|| range.end..state.text().line(n + 2).unwrap().range.start)
                    })
                }
            }));
        }
        let fold_spec = if platform == KeyPlatform::Mac {
            "Cmd-Alt-["
        } else {
            "Ctrl-Shift-["
        };
        match name {
            "pair" => extensions.push(
                keymap_input(vec![KeyBinding {
                    stop_propagation: true,
                    ..KeyBinding::new("Backspace", 1_u8)
                }])
                .with_precedence(Precedence::Highest),
            ), // Unrelated typed group is not read.
            "higher" => extensions.push(
                keymap_input(vec![KeyBinding {
                    stop_propagation: true,
                    ..KeyBinding::new("Backspace", CursorDocEnd)
                }])
                .with_precedence(Precedence::High),
            ),
            "lower" => extensions.push(
                keymap_input(vec![KeyBinding {
                    stop_propagation: true,
                    ..KeyBinding::new("Backspace", Editor(CursorDocEnd))
                }])
                .with_precedence(Precedence::Low),
            ),
            "fold-higher" => extensions.push(
                keymap_input(vec![KeyBinding::new(fold_spec, Editor(CursorDocEnd))])
                    .with_precedence(Precedence::High),
            ),
            "read-only" => extensions.push(StateConfig::default().with_read_only(true).into()),
            "duplicate-decline" => extensions.push(
                keymap_input(vec![KeyBinding::new(fold_spec, Fold); 2])
                    .with_precedence(Precedence::High),
            ),
            _ => {}
        }
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Text(&doc),
                selection,
                Extension::group(extensions),
            )
            .unwrap(),
        );
        let mut keys = CommandKeyDispatcher::new(platform);
        assert_eq!(snapshot(view.state()), *initial, "{name}");
        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let label = format!("{platform:?} {name}/{i}");
            let blocks: Option<Vec<[usize; 2]>> =
                serde_json::from_value(step["blocks"].clone()).unwrap();
            let mut lookups = Vec::new();
            let mut block_at = |pos| {
                lookups.push(pos);
                blocks
                    .as_ref()?
                    .iter()
                    .find(|&&[from, to]| from <= pos && pos <= to)
                    .map(|&[from, to]| from..to)
            };
            let time = step["time"].as_u64().unwrap();
            let result = keys
                .dispatch(
                    &mut view,
                    "editor",
                    event(
                        step["key"].as_str().unwrap(),
                        pos(&step["keyCode"]).try_into().unwrap(),
                        step["mods"].as_str().unwrap(),
                        platform,
                    ),
                    Duration::from_millis(time),
                    CommandGeometry {
                        fold_line_block_at: (blocks.is_some() && !(name == "folds" && i == 3))
                            .then_some(&mut block_at as &mut dyn FnMut(_) -> _),
                        ..Default::default()
                    },
                )
                .unwrap_or_else(|error| panic!("{label}: {error}"));
            let winner = match (name, i) {
                ("pair" | "lower", 0) => Some(PAIR),
                ("pair", 1) => Some(Editor(Undo)),
                ("pair", 2) => Some(Editor(Redo)),
                ("mismatch" | "shift" | "minimal-pair", _) => Some(Editor(DeleteCharBackward)),
                ("higher" | "fold-higher", _) => Some(Editor(CursorDocEnd)),
                ("folds", 0..=3) => Some([Fold, Unfold, FoldAll, UnfoldAll][i]),
                _ => None,
            };
            assert_eq!(
                result.command.map(Editor).or(result.setup_command),
                winner,
                "{label}"
            );
            assert_eq!(json!(lookups), step["lookups"], "{label}");
            assert_eq!(
                json!(std::mem::take(&mut *probes.lock().unwrap())),
                step["probes"],
                "{label}"
            );
            assert_eq!(result.key.handled, step["handled"] == true, "{label}");
            assert_eq!(result.key.stop_propagation, step["stop"] == true, "{label}");
            assert_eq!(result.update.is_some(), step["update"] == true, "{label}");
            if let Some(update) = result.update {
                let [accepted] = update.transactions() else {
                    panic!("{label}: expected one transaction")
                };
                let tr = accepted.transaction();
                let changes: Vec<_> = update
                    .changes()
                    .iter_changes(false)
                    .map(|(old, _, insert)| json!([old.start, old.end, insert.to_lines()]))
                    .collect();
                assert_eq!(json!(changes), step["changes"], "{label}");
                assert_eq!(json!(tr.scroll_into_view), step["scroll"], "{label}");
                assert_eq!(
                    json!(tr.annotation(Transaction::user_event_annotation())),
                    step["event"],
                    "{label}"
                );
                assert_eq!(
                    json!(update.announcements().collect::<Vec<_>>()),
                    step["announcements"],
                    "{label}"
                );
                if result.setup_command.is_some() {
                    assert_eq!(
                        tr.annotation(Transaction::time_annotation()),
                        Some(&time),
                        "{label}"
                    );
                }
            }
            assert_eq!(snapshot(view.state()), step["state"], "{label}");
        }
    }
}

fn fold_event() -> KeyEvent<'static> {
    event("{", 219, "cs", KeyPlatform::Linux)
}

#[test]
fn missing_fold_measurements_fall_through_but_invalid_bounds_stop_routing() {
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[b'{'.into(), 10, b'}'.into()]),
            EditorSelection::single(0, 0),
            Extension::group([
                basic_setup(),
                fold_service(|_, _| Some(1..2)),
                keymap_input(vec![KeyBinding::new("Ctrl-Shift-[", CursorDocEnd)])
                    .with_precedence(Precedence::Low),
            ]),
        )
        .unwrap(),
    );
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let start = view.state().clone();
    let result = keys
        .dispatch(
            &mut view,
            "editor",
            event("[", 219, "ac", KeyPlatform::Linux),
            Duration::ZERO,
            CommandGeometry {
                fold_line_block_at: Some(&mut |pos| (pos == 0).then_some(0..1)),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!result.key.handled && result.update.is_none());
    assert!(view.state().same_snapshot(&start)); // Fold All had a candidate range, but no end block.
    let error = keys
        .dispatch(
            &mut view,
            "editor",
            fold_event(),
            Duration::ZERO,
            CommandGeometry {
                fold_line_block_at: Some(&mut |_| Some(1..2)),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(
        error,
        CommandKeyError::Setup {
            id: Fold,
            error: EditError::InvalidRange
        }
    );
    assert!(view.state().same_snapshot(&start));
    let result = keys
        .dispatch(
            &mut view,
            "editor",
            fold_event(),
            Duration::ZERO,
            CommandGeometry::default(),
        )
        .unwrap();
    assert_eq!(result.command, Some(CursorDocEnd));
    assert!(folded_ranges(view.state()).iter(0).next().is_none());
}

#[test]
fn basic_commands_use_current_configuration_and_the_same_checked_candidate() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let filter = StateConfig::default().with_candidate_filter({
        let observed = observed.clone();
        move |candidate| {
            if candidate.plan().is_user_event("delete.backward") {
                observed.lock().unwrap().push((
                    candidate
                        .plan()
                        .annotation(Transaction::time_annotation())
                        .copied(),
                    candidate.state()?.clone(),
                ));
            }
            Ok(CandidateFilterResult::Keep)
        }
    });
    let preset = Compartment::new();
    let mut view = EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[91, 93, 10, 97, 98, 99]),
            EditorSelection::single(1, 1),
            Extension::group([
                code_folding(),
                preset.of(basic_setup()),
                filter.into(),
                keymap_input(vec![
                    KeyBinding::new("F2", PAIR),
                    KeyBinding::new("F4", UnfoldAll),
                ]),
            ]),
        )
        .unwrap(),
    );
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let press = |keys: &mut CommandKeyDispatcher, view: &mut EditorView, key| {
        keys.dispatch(
            view,
            "editor",
            KeyEvent::new(key, KeyModifiers::default()),
            Duration::from_millis(42),
            CommandGeometry::default(),
        )
        .unwrap()
    };
    let result = press(&mut keys, &mut view, "Backspace");
    assert_eq!(result.setup_command, Some(PAIR));
    let observed = observed.lock().unwrap();
    let [(time, snapshot)] = &observed[..] else {
        panic!("expected exactly one filter call")
    };
    assert_eq!(*time, Some(42));
    assert!(view.state().same_snapshot(snapshot));
    drop(observed);

    let mut undo = HostEvent::new("beforeinput", &HistoryInput::Undo, true, false);
    assert!(view.run_host_event(&mut undo, |_| false));
    assert!(undo.default_prevented());
    assert_eq!(view.state().text().to_units(), [91, 93, 10, 97, 98, 99]);
    view.dispatch(&[TransactionSpec {
        effects: &[preset.reconfigure(minimal_setup()), fold_effect().of(3..5)],
        ..Default::default()
    }])
    .unwrap();
    assert_eq!(view.state().selection().main().head(), 1);
    assert!(folded_ranges(view.state()).iter(0).next().is_some());
    let start = view.state().clone();
    assert!(!press(&mut keys, &mut view, "F2").key.handled);
    assert!(!press(&mut keys, &mut view, "F4").key.handled);
    assert!(view.state().same_snapshot(&start));
}
