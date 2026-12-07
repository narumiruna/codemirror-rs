//! Stock platform routes, with the history extension, its bare field, or only its facet.
use codemirror_rs::{
    Transaction,
    commands::bindings::{
        CommandId, default_keymap, emacs_style_keymap, history_keymap, indent_with_tab,
        standard_keymap,
    },
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionPlan,
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        commands::{bidi_group_geometry, history, wrapped_text_geometry},
        history::{
            HISTORY_FIELD, INVERTED_EFFECTS, can_redo_selection, can_undo_selection, redo_depth,
            undo_depth,
        },
        view::{
            EditorView,
            keymap::{KeyDispatcher, KeyEvent, KeyModifiers, KeyPlatform, keymap_input},
        },
    },
    view::bidi::Direction,
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};
fn data(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}
fn event<'a>(name: &'a Value, code: &Value, mods: &Value, platform: KeyPlatform) -> KeyEvent<'a> {
    let m = mods.as_str().unwrap();
    KeyEvent::from_legacy_key_code(
        name.as_str(),
        code.as_u64().unwrap() as u16,
        KeyModifiers {
            alt: m.contains('a'),
            control: m.contains('c'),
            meta: m.contains('m'),
            shift: m.contains('s'),
        },
        platform,
    )
}

fn check_routing(platform: KeyPlatform, catalog: &str, routing: &Value) {
    let bindings = match catalog {
        "standardKeymap" => standard_keymap(),
        "defaultKeymap" => default_keymap(),
        "emacsStyleKeymap" => emacs_style_keymap(),
        "historyKeymap" => history_keymap(),
        "indentWithTab" => vec![indent_with_tab()],
        _ => unreachable!(),
    };
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[]),
        EditorSelection::single(0, 0),
        keymap_input(bindings),
    )
    .unwrap();
    let mut keys = KeyDispatcher::<CommandId>::new(platform);
    for r in routing.as_array().unwrap() {
        let mut calls = vec![];
        let key = keys
            .dispatch(
                &state,
                "editor",
                event(&r[0], &r[1], &r[2], platform),
                Duration::ZERO,
                |id| {
                    calls.push(id.upstream_name());
                    false
                },
            )
            .unwrap();
        assert_eq!(json!(calls), r[3], "{platform:?}: {catalog}: {r}");
        assert_eq!(key.handled, r[4], "{platform:?}: {catalog}: {r}");
    }
}

#[test]
fn platform_bindings_and_history_presence_match_pinned_realms() {
    for line in
        include_str!("../../commands/tests/fixtures/projected_motion/platform_keys.jsonl").lines()
    {
        let row = data(line);
        let platform = match row["platform"].as_str().unwrap() {
            "MacIntel" => KeyPlatform::Mac,
            "Win32" => KeyPlatform::Windows,
            "Linux x86_64" => KeyPlatform::Linux,
            "unknown" => KeyPlatform::Other,
            _ => unreachable!(),
        };
        if let Some(catalog) = row["catalog"].as_str() {
            check_routing(platform, catalog, &row["routing"]);
            continue;
        }
        let mode = row["mode"].as_str().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let ext = Extension::group([
            match mode {
                "installed" => history(Default::default()),
                "field" => (&*HISTORY_FIELD).into(),
                "inverter" => Extension::default(),
                _ => unreachable!(),
            },
            INVERTED_EFFECTS.of(Arc::new(move |_| {
                counter.fetch_add(1, Relaxed);
                Ok(vec![])
            })),
            keymap_input(
                default_keymap()
                    .into_iter()
                    .chain(history_keymap())
                    .chain([indent_with_tab()])
                    .collect(),
            ),
        ]);
        let units: Vec<_> = "one two  three".encode_utf16().collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap();
        let mut view = EditorView::new(state);
        let mut plan = TransactionPlan::new(
            ChangeSet::of(
                units.len(),
                [Change::new(0..0, Text::from_units(&[33]).unwrap())],
            )
            .unwrap(),
        );
        plan.selection = Some(EditorSelection::single(1, 1));
        plan.annotations
            .push(Transaction::user_event_annotation().of("seed".into()));
        view.dispatch(&[plan.as_spec()]).unwrap();
        let mut keys = CommandKeyDispatcher::new(platform);
        for step in row["steps"].as_array().unwrap() {
            let event = event(&step["key"], &step["code"], &step["mods"], platform);
            let start = view.state().clone();
            let mut horizontal = bidi_group_geometry(&start, |_| Direction::Ltr);
            let mut boundary = wrapped_text_geometry(&start, |_, _| None);
            let key = keys
                .dispatch(
                    &mut view,
                    "editor",
                    event,
                    Duration::from_secs(1),
                    CommandGeometry {
                        main_direction: Some(Direction::Ltr),
                        horizontal: Some(&mut horizontal),
                        line_boundary: Some(&mut boundary),
                        ..Default::default()
                    },
                )
                .unwrap();
            let label = format!("{platform:?} {mode} {event:?}");
            assert_eq!(step["handled"], key.key.handled, "{label}");
            assert_eq!(
                step["tx"],
                json!(key.update.map(|u| {
                    u.transactions()
                        .iter()
                        .map(|t| {
                            json!([
                                data(&t.changes().to_json()),
                                t.transaction()
                                    .annotation(Transaction::user_event_annotation()),
                                t.transaction().scroll_into_view
                            ])
                        })
                        .collect::<Vec<_>>()
                })),
                "{label}"
            );
            let state = view.state();
            assert_eq!(step["inverted"], calls.load(Relaxed), "{label}");
            assert_eq!(
                step["doc"],
                String::from_utf16(&state.text().to_units()).unwrap(),
                "{label}"
            );
            assert_eq!(step["sel"], data(&state.selection().to_json()), "{label}");
            assert_eq!(
                step["queries"],
                json!([
                    undo_depth(state).unwrap(),
                    redo_depth(state).unwrap(),
                    can_undo_selection(state).unwrap(),
                    can_redo_selection(state).unwrap()
                ]),
                "{label}"
            );
        }
    }
}
