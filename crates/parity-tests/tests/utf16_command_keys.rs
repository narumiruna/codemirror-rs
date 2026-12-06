//! Replay installed Commands key bindings against verified local npm archives.

use std::{
    cell::RefCell,
    collections::VecDeque,
    ops::Range,
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    Assoc, EditError, Transaction,
    commands::bindings::{
        CommandId, TabFocusMode, default_keymap, emacs_style_keymap, history_keymap,
        indent_with_tab,
    },
    language_data::json_language,
    utf16::{
        CandidateFilterResult, ChangePermission, ChangeSpec, EditorSelection, EditorState,
        Extension, Precedence, SelectionRange, StateConfig, StateEffectType, Text, TextInput,
        TransactionChanges, TransactionExtension, TransactionSpec,
        command_keys::{CommandGeometry, CommandKeyDispatcher, CommandKeyError},
        commands::{GroupGeometry, LineBoundaryGeometry, PageViewport, VerticalGeometry},
        history::{HISTORY_FIELD, history_field_json, installed_history},
        view::{
            EditorView,
            keymap::{KeyBinding, KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
        },
    },
    view::bidi::Direction,
};
use serde_json::{Value, json};

fn show(r: &SelectionRange) -> Value {
    json!([
        r.anchor(),
        r.head(),
        r.assoc()
            .map_or(0, |a| if a == Assoc::After { 1 } else { -1 }),
        r.bidi_level(),
        r.goal_column(),
        r.undirectional()
    ])
}

fn pos(n: &Value) -> usize {
    serde_json::from_value(n.clone()).unwrap()
}

fn caret(r: &Value) -> SelectionRange {
    assert_eq!(r[0], r[1]);
    EditorSelection::cursor(
        pos(&r[1]),
        match r[2].as_i64().unwrap() {
            -1 => Some(Assoc::Before),
            0 => None,
            1 => Some(Assoc::After),
            _ => unreachable!(),
        },
        serde_json::from_value(r[3].clone()).unwrap(),
        r[4].as_f64(),
    )
}

struct Trace<'a>(&'a RefCell<VecDeque<Value>>);

impl Trace<'_> {
    fn next(&self, args: Value) -> Value {
        let call = self
            .0
            .borrow_mut()
            .pop_front()
            .expect("unexpected geometry query");
        let args = args.as_array().unwrap();
        assert_eq!(&call.as_array().unwrap()[..args.len()], args);
        call
    }
}

impl GroupGeometry for Trace<'_> {
    fn move_by_char(
        &mut self,
        _: SelectionRange,
        _: Assoc,
        _: &mut dyn FnMut(&[u16]) -> bool,
    ) -> Option<SelectionRange> {
        panic!("these replay keys do not request a group walk")
    }

    fn move_single_char(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
    ) -> Option<SelectionRange> {
        Some(caret(
            &self.next(json!(["char", show(&start), direction == Assoc::After]))[3],
        ))
    }
}

impl LineBoundaryGeometry for Trace<'_> {
    fn line_block_at(&mut self, head: usize) -> Option<Range<usize>> {
        let call = self.next(json!(["block", head]));
        Some(pos(&call[2])..pos(&call[3]))
    }

    fn move_to_boundary(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
        wrap: bool,
    ) -> Option<SelectionRange> {
        Some(caret(
            &self.next(json!([
                "boundary",
                show(&start),
                direction == Assoc::After,
                wrap
            ]))[4],
        ))
    }
}

impl VerticalGeometry for Trace<'_> {
    fn move_vertically(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
        distance: Option<f64>,
    ) -> Option<SelectionRange> {
        Some(caret(
            &self.next(json!([
                "vertical",
                show(&start),
                direction == Assoc::After,
                distance
            ]))[4],
        ))
    }
}

fn builtin() -> Extension {
    Extension::group([
        keymap_input(default_keymap()),
        keymap_input(history_keymap()),
        installed_history(Default::default()),
    ])
}

fn mods(keys: &str) -> KeyModifiers {
    KeyModifiers {
        alt: keys.contains('a'),
        control: keys.contains('c'),
        shift: keys.contains('s'),
        meta: keys.contains('m'),
    }
}

#[test]
fn pinned_key_sequences_match_accepted_state_and_history() {
    for line in include_str!("fixtures/utf16_command_keys.jsonl").lines() {
        let scenario: Value = serde_json::from_str(line).unwrap();
        let name = scenario["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(scenario["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let head = pos(&scenario["head"]);
        let extended = StateEffectType::new();
        let mut config = StateConfig::default()
            .with_read_only(scenario["readOnly"] == true)
            .with_transaction_extender({
                let extended = extended.clone();
                move |_, _| TransactionExtension {
                    effects: vec![extended.of(true)],
                    ..Default::default()
                }
            });
        if scenario["filter"] == true {
            config = config.with_change_filter(|_, tr| {
                if tr.doc_changed() && !tr.is_user_event("input") {
                    ChangePermission::Reject
                } else {
                    ChangePermission::Allow
                }
            });
        }
        let language = if scenario["syntax"] == true {
            json_language().utf16_extension()
        } else {
            Extension::default()
        };
        let emacs = if scenario["emacs"] == true {
            keymap_input(emacs_style_keymap())
        } else {
            Extension::default()
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(head, head),
            Extension::group([emacs, builtin(), config.into(), language]),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        if let Some(seed) = scenario["seed"].as_str() {
            let units: Vec<_> = seed.encode_utf16().collect();
            view.dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range: doc.len()..doc.len(),
                    insert: TextInput::Units(&units),
                }])),
                annotations: &[Transaction::time_annotation().of(100)],
                ..Default::default()
            }])
            .unwrap();
        }
        let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
        for (i, step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
            let label = format!("{name}, key {i}: {} {}", step["mods"], step["key"]);
            let before = view.state().clone();
            let calls: RefCell<VecDeque<Value>> =
                RefCell::new(serde_json::from_value(step["calls"].clone()).unwrap());
            let (mut horizontal, mut vertical, mut line_boundary) =
                (Trace(&calls), Trace(&calls), Trace(&calls));
            let result = keys
                .dispatch(
                    &mut view,
                    "editor",
                    KeyEvent::from_legacy_key_code(
                        step["key"].as_str(),
                        pos(&step["code"]) as u16,
                        mods(step["mods"].as_str().unwrap()),
                        KeyPlatform::Linux,
                    ),
                    Duration::from_millis(100 + 1000 * (i as u64 + 1)),
                    CommandGeometry {
                        main_direction: Some(if scenario["rtl"] == true {
                            Direction::Rtl
                        } else {
                            Direction::Ltr
                        }),
                        horizontal: Some(&mut horizontal),
                        vertical: Some(&mut vertical),
                        line_boundary: Some(&mut line_boundary),
                        ..Default::default()
                    },
                )
                .unwrap_or_else(|err| panic!("{label}: {err}"));
            assert!(calls.borrow().is_empty(), "{label}: unused geometry");
            assert_eq!(
                json!(result.command.map(CommandId::upstream_name)),
                step["accepted"],
                "{label}"
            );
            assert_eq!(result.key.handled, step["handled"] == true, "{label}");
            assert_eq!(
                result.key.stop_propagation,
                step["stopped"] == true,
                "{label}"
            );
            let state = view.state();
            let doc: Vec<_> = state
                .text()
                .cursor_lines()
                .map(|line| line.to_units())
                .collect();
            assert_eq!(json!(doc), step["doc"], "{label}");
            assert_eq!(
                json!(
                    state
                        .selection()
                        .ranges()
                        .iter()
                        .map(show)
                        .collect::<Vec<_>>()
                ),
                step["selection"],
                "{label}"
            );
            assert_eq!(
                json!(state.selection().main_index()),
                step["main"],
                "{label}"
            );
            let history = state.field(&HISTORY_FIELD).unwrap().unwrap();
            assert_eq!(
                json!([history.undo_depth(), history.redo_depth()]),
                step["depths"],
                "{label}"
            );
            let wire: Value = serde_json::from_str(
                &state
                    .to_json_with_fields(&[history_field_json("history")])
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(wire["history"], step["history"], "{label}");
            let tx = result.update.map_or(Value::Null, |update| {
                assert!(update.start_state().same_snapshot(&before), "{label}");
                assert!(update.state().same_snapshot(state), "{label}");
                let [step] = update.transactions() else { panic!("{label}: expected one accepted transaction") };
                let tr = step.transaction();
                json!({"changes": serde_json::from_str::<Value>(&step.changes().to_json()).unwrap(),
                    "selectionSet": step.selection_set(), "scroll": tr.scroll_into_view,
                    "event": tr.annotation(Transaction::user_event_annotation()),
                    "extended": tr.effects.iter().filter(|effect| effect.get(&extended).is_some()).count()})
            });
            assert_eq!(tx, step["tx"], "{label}");
            assert_eq!(state.same_snapshot(&before), tx.is_null(), "{label}");
        }
    }
}

#[test]
fn page_key_uses_the_host_clock_for_both_hook_passes() {
    struct Page;

    impl VerticalGeometry for Page {
        fn move_vertically(
            &mut self,
            _: SelectionRange,
            direction: Assoc,
            distance: Option<f64>,
        ) -> Option<SelectionRange> {
            assert_eq!(direction, Assoc::After);
            assert_eq!(distance, Some(45.0));
            Some(EditorSelection::cursor(2, None, None, None))
        }

        fn page_viewport(&mut self) -> Option<PageViewport> {
            Some(PageViewport {
                client_height: 16.0,
                scroll_height: 16.0,
                window_height: 50.0,
                default_line_height: 16.0,
                margin_top: 0.0,
                margin_bottom: 0.0,
            })
        }
    }

    let times = Arc::new(Mutex::new(Vec::new()));
    let output = times.clone();
    let config = StateConfig::default().with_change_filter(move |_, plan| {
        output
            .lock()
            .unwrap()
            .push(plan.annotation(Transaction::time_annotation()).copied());
        ChangePermission::Allow
    });
    let mut view = view(config.into());
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let result = keys
        .dispatch(
            &mut view,
            "editor",
            KeyEvent::from_legacy_key_code(Some("PageDown"), 34, mods(""), KeyPlatform::Linux),
            Duration::from_millis(1800),
            CommandGeometry {
                vertical: Some(&mut Page),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(result.command, Some(CommandId::CursorPageDown));
    assert_eq!(*times.lock().unwrap(), [Some(1800), Some(1800)]);
    assert_eq!(view.state().selection().main().head(), 2);
}

fn view(extensions: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[0xd800, b'a'.into()]),
            EditorSelection::single(0, 0),
            Extension::group([builtin(), extensions]),
        )
        .unwrap(),
    )
}

#[test]
fn absent_geometry_declines_but_keymap_precedence_and_cancellation_remain() {
    use CommandId::*;
    let mut view = view(
        keymap_input(vec![
            KeyBinding {
                stop_propagation: true,
                ..KeyBinding::new("ArrowRight", CursorDocEnd)
            },
            KeyBinding::new("Enter", CursorLineDown),
        ])
        .with_precedence(Precedence::High),
    );
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let mut press = |key, flags| {
        keys.dispatch(
            &mut view,
            "editor",
            KeyEvent::new(key, mods(flags)),
            Duration::ZERO,
            CommandGeometry::default(),
        )
        .unwrap()
    };
    let arrow = press("ArrowRight", "");
    assert_eq!(arrow.command, Some(CursorDocEnd));
    assert!(arrow.key.handled && arrow.key.stop_propagation);
    assert_eq!(press("Enter", "").command, Some(InsertNewlineAndIndent));
    let arrow = press("ArrowLeft", "");
    assert!(arrow.key.handled && arrow.command.is_none() && arrow.update.is_none());
    assert!(!press("PageDown", "").key.handled);
    assert!(press("Home", "").key.handled);
    assert!(!press("ArrowLeft", "a").key.handled);
    let no_indent = press("\\", "ca");
    assert!(no_indent.key.handled && no_indent.update.is_none());
    assert_eq!(no_indent.command, Some(IndentSelection));
    assert_eq!(
        view.state().text().to_units(),
        [0xd800, b'a'.into(), b'\n'.into()]
    );
}

#[test]
fn mac_tab_focus_and_history_shortcuts_use_platform_bindings() {
    use CommandId::*;
    let mut view = view(keymap_input(vec![indent_with_tab()]));
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Mac);
    let mut press = |keys: &mut CommandKeyDispatcher, key, flags, time| {
        keys.dispatch(
            &mut view,
            "editor",
            KeyEvent::new(key, mods(flags)),
            Duration::from_millis(time),
            CommandGeometry::default(),
        )
        .unwrap()
    };
    assert!(!press(&mut keys, "m", "c", 0).key.handled);
    assert_eq!(
        press(&mut keys, "m", "as", 1).command,
        Some(ToggleTabFocusMode)
    );
    assert_eq!(keys.tab_focus_mode(), TabFocusMode::Persistent);
    assert!(!press(&mut keys, "Tab", "s", 2).key.handled);
    assert_eq!(
        press(&mut keys, "m", "as", 3).command,
        Some(ToggleTabFocusMode)
    );
    assert!(!press(&mut keys, "Escape", "", 4).key.handled);
    assert!(!press(&mut keys, "Tab", "", 2004).key.handled);
    assert_eq!(press(&mut keys, "Tab", "", 2005).command, Some(IndentMore));
    assert_eq!(press(&mut keys, "z", "m", 2006).command, Some(Undo));
    assert!(!press(&mut keys, "y", "m", 2007).key.handled);
    assert_eq!(press(&mut keys, "z", "ms", 2008).command, Some(Redo));
}

#[test]
fn scoped_handlers_do_not_use_the_editors_tab_focus_gate() {
    use CommandId::*;
    let mut view = view(keymap_input(vec![KeyBinding {
        scope: "panel".into(),
        ..KeyBinding::new("Tab", CursorDocEnd)
    }]));
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let mut press = |scope, key, modifiers| {
        keys.dispatch(
            &mut view,
            scope,
            KeyEvent::new(key, mods(modifiers)),
            Duration::ZERO,
            CommandGeometry::default(),
        )
        .unwrap()
    };
    assert_eq!(press("editor", "m", "c").command, Some(ToggleTabFocusMode));
    assert!(!press("editor", "Tab", "").key.handled);
    assert_eq!(press("panel", "Tab", "").command, Some(CursorDocEnd));
    assert_eq!(press("editor", "m", "c").command, Some(ToggleTabFocusMode));
    assert!(!press("panel", "Escape", "").key.handled);
    assert_eq!(keys.tab_focus_mode(), TabFocusMode::Disabled);
}

#[test]
fn installed_replays_publish_the_exact_extended_candidate() {
    let filtered = Arc::new(Mutex::new(Vec::new()));
    let extended = Arc::new(Mutex::new(Vec::new()));
    let config = StateConfig::default()
        .with_candidate_filter({
            let filtered = filtered.clone();
            move |p| {
                filtered.lock().unwrap().push(p.state()?.clone());
                Ok(CandidateFilterResult::Keep)
            }
        })
        .with_optional_candidate_extender({
            let extended = extended.clone();
            move |p| {
                extended.lock().unwrap().push(p.state()?.clone());
                Ok(None)
            }
        });
    let mut view = view(config.into());
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    for (key, flags, is_filtered) in [("Enter", "", true), ("z", "c", false), ("y", "c", false)] {
        let result = keys
            .dispatch(
                &mut view,
                "editor",
                KeyEvent::new(key, mods(flags)),
                Duration::ZERO,
                CommandGeometry::default(),
            )
            .unwrap();
        let update = result.update.unwrap();
        let ext = std::mem::take(&mut *extended.lock().unwrap());
        assert_eq!(ext.len(), 1);
        assert!(update.state().same_snapshot(&ext[0]));
        let filter = std::mem::take(&mut *filtered.lock().unwrap());
        assert_eq!(filter.len(), usize::from(is_filtered));
        if let Some(candidate) = filter.first() {
            assert!(update.state().same_snapshot(candidate));
        }
    }
}

#[test]
fn invalid_measured_command_does_not_fall_through_or_publish() {
    struct Missing;
    impl VerticalGeometry for Missing {
        fn move_vertically(
            &mut self,
            _: SelectionRange,
            _: Assoc,
            _: Option<f64>,
        ) -> Option<SelectionRange> {
            None
        }
    }
    let mut view = view(
        keymap_input(vec![KeyBinding::new("ArrowDown", CommandId::CursorDocEnd)])
            .with_precedence(Precedence::Low),
    );
    let starting = view.state().clone();
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let error = keys
        .dispatch(
            &mut view,
            "editor",
            KeyEvent::new("ArrowDown", mods("")),
            Duration::ZERO,
            CommandGeometry {
                vertical: Some(&mut Missing),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(matches!(
        error,
        CommandKeyError::Command {
            id: CommandId::CursorLineDown,
            error: EditError::InvalidSelection
        }
    ));
    assert!(view.state().same_snapshot(&starting));
}
