//! Replay measured lossless Delete Line through the installed key dispatcher.

use std::{cell::RefCell, collections::VecDeque, ops::Range, time::Duration};

use codemirror_rs::{
    Assoc, EditError, Transaction,
    commands::bindings::{
        CommandId, default_keymap, emacs_style_keymap, history_keymap, standard_keymap,
    },
    utf16::{
        ChangePermission, EditorSelection, EditorState, Extension, RangeSet, SelectionRange,
        StateConfig, Text, TextInput, UnitRange,
        command_keys::{CommandGeometry, CommandKeyDispatcher, CommandKeyError},
        commands::{DeleteLineWrap, LineBoundaryGeometry, VerticalGeometry},
        history::{HISTORY_FIELD, history_field_json, installed_history},
        setup::basic_setup,
        view::{
            ATOMIC_RANGES, AtomicRange, EditorView,
            keymap::{KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
        },
    },
};
use serde_json::{Value, json};

fn pos(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn association(assoc: Option<Assoc>) -> i32 {
    match assoc {
        Some(Assoc::Before) => -1,
        Some(Assoc::After) => 1,
        None => 0,
    }
}

fn parse_range(r: &Value) -> SelectionRange {
    EditorSelection::range(
        pos(&r[0]),
        pos(&r[1]),
        r[4].as_f64(),
        r[3].as_u64().map(|level| level as u8),
        match r[2].as_i64().unwrap() {
            -1 => Some(Assoc::Before),
            0 => None,
            1 => Some(Assoc::After),
            _ => unreachable!(),
        },
    )
}

fn show_range(r: &SelectionRange) -> Value {
    json!([
        r.anchor(),
        r.head(),
        association(r.assoc()),
        r.bidi_level(),
        r.goal_column(),
        r.undirectional(),
    ])
}

struct Trace<'a> {
    calls: &'a RefCell<VecDeque<Value>>,
    wraps: bool,
}

impl Trace<'_> {
    fn next(&self, args: Value) -> Value {
        let call = self
            .calls
            .borrow_mut()
            .pop_front()
            .expect("unexpected layout call");
        let args = args.as_array().unwrap();
        assert_eq!(&call.as_array().unwrap()[..args.len()], args);
        call
    }
}

impl VerticalGeometry for Trace<'_> {
    fn delete_line_wrap(&mut self, head: usize, assoc: Assoc) -> Option<DeleteLineWrap> {
        if !self.wraps {
            return None;
        }
        let call = self.next(json!(["wrap", head, association(Some(assoc))]));
        let bounds = call[3].as_array()?;
        Some(DeleteLineWrap {
            block_bottom: bounds[0].as_f64().unwrap(),
            caret_bottom: bounds[1].as_f64().unwrap(),
            default_line_height: bounds[2].as_f64().unwrap(),
        })
    }

    fn move_vertically(
        &mut self,
        start: SelectionRange,
        direction: Assoc,
        distance: Option<f64>,
    ) -> Option<SelectionRange> {
        let call = self.next(json!([
            "move",
            show_range(&start),
            direction == Assoc::After
        ]));
        assert_eq!(distance, call[3].as_f64());
        Some(parse_range(&call[4]))
    }
}

impl LineBoundaryGeometry for Trace<'_> {
    fn line_block_at(&mut self, head: usize) -> Option<Range<usize>> {
        let call = self.next(json!(["block", head]));
        Some(pos(&call[2])..pos(&call[3]))
    }

    fn move_to_boundary(&mut self, _: SelectionRange, _: Assoc, _: bool) -> Option<SelectionRange> {
        panic!("none of these keys ask to measure a row boundary")
    }
}

#[test]
fn measured_delete_line_through_pinned_command_keys() {
    for row in include_str!("fixtures/utf16_measured_delete_line.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let platform = match row["platform"].as_str().unwrap() {
            "linux" => KeyPlatform::Linux,
            "mac" => KeyPlatform::Mac,
            other => panic!("unknown platform {other}"),
        };
        let doc = Text::from_json(row["doc"].as_str().unwrap()).unwrap();
        let selection = EditorSelection::new(
            row["selection"]
                .as_array()
                .unwrap()
                .iter()
                .map(parse_range)
                .collect(),
            row["main"].as_u64().unwrap_or(0) as usize,
        )
        .unwrap();
        let separator: Vec<_> = row["separator"]
            .as_str()
            .unwrap_or("")
            .encode_utf16()
            .collect();
        let mut config = StateConfig::new(&separator, true).with_read_only(row["readOnly"] == true);
        if row["filter"] == true {
            config = config.with_change_filter(|_, _| ChangePermission::Reject);
        }
        let mut extensions = vec![config.into()];
        if row["basic"] == true {
            extensions.push(basic_setup());
        } else {
            let catalog = match row["catalog"].as_str() {
                Some("standardKeymap") => standard_keymap(),
                Some("emacsStyleKeymap") => emacs_style_keymap(),
                None => default_keymap(),
                other => panic!("unknown catalog {other:?}"),
            };
            extensions.extend([
                keymap_input(catalog),
                keymap_input(history_keymap()),
                installed_history(Default::default()),
            ]);
        }
        if let Some(atoms) = row["atoms"].as_array() {
            // Put each atom in its own set to exercise crossing into another set.
            extensions.extend(atoms.iter().map(|atom| {
                ATOMIC_RANGES.of(RangeSet::of(
                    vec![UnitRange {
                        from: pos(&atom[0]),
                        to: pos(&atom[1]),
                        value: AtomicRange,
                    }],
                    false,
                )
                .unwrap())
            }));
        }
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            selection,
            Extension::group(extensions),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        let mut dispatcher = CommandKeyDispatcher::new(platform);
        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let key = step["key"].as_str().unwrap();
            let mods = step["mods"].as_str().unwrap();
            let label = format!("{name}, step {i}: {mods}-{key}");
            let calls = RefCell::new(
                serde_json::from_value::<VecDeque<Value>>(step["calls"].clone()).unwrap(),
            );
            let mut vertical = Trace {
                calls: &calls,
                wraps: row["lineHeight"].is_number(),
            };
            let mut boundary = Trace {
                calls: &calls,
                wraps: false,
            };
            let result = dispatcher
                .dispatch(
                    &mut view,
                    "editor",
                    KeyEvent::from_legacy_key_code(
                        Some(key),
                        pos(&step["code"]) as u16,
                        KeyModifiers {
                            control: mods.contains('c'),
                            meta: mods.contains('m'),
                            shift: mods.contains('s'),
                            ..Default::default()
                        },
                        platform,
                    ),
                    Duration::from_millis(2_000 + i as u64 * 1_000),
                    CommandGeometry {
                        vertical: Some(&mut vertical),
                        line_boundary: Some(&mut boundary),
                        ..Default::default()
                    },
                )
                .unwrap_or_else(|error| panic!("{label}: {error}"));
            assert_eq!(
                result.command.map(CommandId::upstream_name),
                step["accepted"].as_str(),
                "{label}"
            );
            assert_eq!(result.key.handled, step["handled"], "{label}");
            assert_eq!(result.key.stop_propagation, step["stopped"], "{label}");
            assert!(calls.borrow().is_empty(), "{label}: unused layout calls");
            let state = view.state();
            assert_eq!(state.text().to_json(), step["doc"], "{label}");
            assert_eq!(
                state.selection().main_index(),
                pos(&step["main"]),
                "{label}"
            );
            assert_eq!(
                state
                    .selection()
                    .ranges()
                    .iter()
                    .map(show_range)
                    .collect::<Value>(),
                step["selection"],
                "{label}"
            );
            let history = state.field(&HISTORY_FIELD).unwrap().unwrap();
            assert_eq!(
                json!([history.undo_depth(), history.redo_depth()]),
                step["depths"],
                "{label}"
            );
            // Read the raw history value: serde_json strings cannot represent lone surrogates.
            let saved = state
                .to_json_with_fields(&[history_field_json("history")])
                .unwrap();
            let fields: std::collections::BTreeMap<String, &serde_json::value::RawValue> =
                serde_json::from_str(&saved).unwrap();
            assert_eq!(fields["history"].get(), step["history"], "{label}");
            match result.update {
                None => assert_eq!(step["tx"], Value::Null, "{label}"),
                Some(update) => {
                    let [accepted] = update.transactions() else {
                        panic!("{label}: one transaction expected")
                    };
                    let tx = accepted.transaction();
                    let expected = &step["tx"];
                    assert_eq!(accepted.changes().to_json(), expected["changes"], "{label}");
                    assert_eq!(tx.inverse.to_json(), expected["inverse"], "{label}");
                    assert_eq!(tx.scroll_into_view, expected["scroll"], "{label}");
                    assert_eq!(
                        accepted.selection_set(),
                        expected["selectionSet"],
                        "{label}"
                    );
                    assert_eq!(
                        tx.annotation(Transaction::user_event_annotation())
                            .map(String::as_str),
                        expected["event"].as_str(),
                        "{label}"
                    );
                }
            }
        }
    }
}

#[test]
fn missing_or_invalid_layout_does_not_edit_and_the_legacy_override_wins() {
    struct PartialGeometry {
        bad_wrap: bool,
        moved: usize,
    }
    impl VerticalGeometry for PartialGeometry {
        fn delete_line_wrap(&mut self, _: usize, _: Assoc) -> Option<DeleteLineWrap> {
            self.bad_wrap.then_some(DeleteLineWrap {
                block_bottom: f64::INFINITY,
                caret_bottom: 10.0,
                default_line_height: 16.0,
            })
        }

        fn move_vertically(
            &mut self,
            start: SelectionRange,
            _: Assoc,
            _: Option<f64>,
        ) -> Option<SelectionRange> {
            assert!(
                !self.bad_wrap,
                "invalid measurements must not reach the mover"
            );
            self.moved += 1;
            (start.head() == 0).then(|| EditorSelection::cursor(2, None, None, None))
        }
    }

    let doc = Text::from_json(r#"["a","b","c","d"]"#).unwrap();
    let select = EditorSelection::new(
        vec![SelectionRange::new(0, 0), SelectionRange::new(4, 4)],
        1,
    )
    .unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        select.clone(),
        Extension::group([
            StateConfig::new(&[], true).into(),
            keymap_input(default_keymap()),
        ]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let mut dispatcher = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let event = KeyEvent::from_legacy_key_code(
        Some("K"),
        75,
        KeyModifiers {
            control: true,
            shift: true,
            ..Default::default()
        },
        KeyPlatform::Linux,
    );
    let mut dispatch = |view: &mut EditorView, geometry: CommandGeometry<'_>| {
        dispatcher.dispatch(view, "editor", event, Duration::ZERO, geometry)
    };
    let mut partial = PartialGeometry {
        bad_wrap: false,
        moved: 0,
    };
    let result = dispatch(
        &mut view,
        CommandGeometry {
            vertical: Some(&mut partial),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(partial.moved, 2);
    assert!(!result.key.handled);
    assert!(result.update.is_none());

    let mut invalid = PartialGeometry {
        bad_wrap: true,
        moved: 0,
    };
    let result = dispatch(
        &mut view,
        CommandGeometry {
            vertical: Some(&mut invalid),
            ..Default::default()
        },
    );
    assert!(matches!(
        result,
        Err(CommandKeyError::Command {
            id: CommandId::DeleteLine,
            error: EditError::InvalidRange
        })
    ));
    assert_eq!(invalid.moved, 0);
    assert_eq!(view.state().text(), &doc);
    assert_eq!(view.state().selection(), &select);

    let mut override_move =
        |start: SelectionRange| Some(EditorSelection::cursor(start.head() + 2, None, None, None));
    let result = dispatch(
        &mut view,
        CommandGeometry {
            vertical: Some(&mut invalid),
            delete_line_down: Some(&mut override_move),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(result.command, Some(CommandId::DeleteLine));
    assert_eq!(view.state().text().to_json(), r#"["b","d"]"#);
}
