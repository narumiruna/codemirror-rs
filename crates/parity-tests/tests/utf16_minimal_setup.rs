use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    Precedence,
    language::{HighlightProperties, HighlightTag},
    utf16::{
        ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput, TransactionChanges,
        TransactionSpec,
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        history::HISTORY_FIELD,
        setup::minimal_setup,
        theme_one_dark::highlighting_for_context,
        view::{
            EditorView,
            events::{HistoryInput, HostEvent, host_event_handler, host_event_observer},
            keymap::{KeyEvent, KeyModifiers, KeyPlatform, keymap_inputs},
            selection_layers::{get_draw_selection_config, layer_metadata},
            special_chars::{SpecialCharWidget, special_char_appearance, special_char_decorations},
            update_listener,
        },
    },
};
use serde_json::{Value, json};

#[test]
fn minimal_setup_matches_pinned_groups_and_routed_history() {
    let log = Arc::new(Mutex::new(Vec::<Value>::new()));
    let handler = |name: &'static str| {
        let log = log.clone();
        host_event_handler("beforeinput", move |_, event| {
            log.lock()
                .unwrap()
                .push(json!([name, event.default_prevented()]));
            Ok(false)
        })
    };
    let observer = host_event_observer("beforeinput", {
        let log = log.clone();
        move |_, event| {
            log.lock()
                .unwrap()
                .push(json!(["observe", event.default_prevented()]));
            Ok(())
        }
    });
    let listener = update_listener({
        let log = log.clone();
        move |report| {
            for step in report.transactions() {
                for kind in ["undo", "redo"] {
                    if step.transaction().is_user_event(kind) {
                        log.lock().unwrap().push(json!(["update", kind]));
                    }
                }
            }
            Ok(())
        }
    });
    let text = Text::from_json(r#"["a\ud83d\ude00b\r\n","\ud800x\u200b","\udc00"]"#).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(2, 2),
        Extension::group([
            minimal_setup(),
            minimal_setup(),
            listener,
            observer,
            handler("high").with_precedence(Precedence::High),
            handler("low").with_precedence(Precedence::Low),
        ]),
    )
    .unwrap();
    assert_eq!(keymap_inputs(&state).unwrap().len(), 1);
    let mut view = EditorView::new(state);
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    for (index, row) in include_str!("fixtures/utf16_minimal_setup.jsonl")
        .lines()
        .enumerate()
    {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        match name {
            "initial" | "already-canceled-undo" => {
                // The browser does not route an event that was canceled before
                // delivery. The native host also does not deliver it here.
            }
            "empty-undo" | "uncancelable-empty-redo" | "native-undo" => {
                let input = if name == "uncancelable-empty-redo" {
                    HistoryInput::Redo
                } else {
                    HistoryInput::Undo
                };
                let mut event = HostEvent::new(
                    "beforeinput",
                    &input,
                    name != "uncancelable-empty-redo",
                    false,
                );
                let accepted = view.run_host_event(&mut event, |_| false);
                assert_eq!(accepted, name == "native-undo", "{name}");
                assert_eq!(json!(event.default_prevented()), row["prevented"], "{name}");
            }
            "edit-at-pair-interior" => {
                let changes = ChangeSet::from_json(r#"[2,[1,"z"],9]"#).unwrap();
                view.dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&changes)),
                    user_event: Some("input.type"),
                    ..Default::default()
                }])
                .unwrap();
            }
            "command-redo" | "command-select-all" => {
                let (key, code) = if name == "command-redo" {
                    ("y", 89)
                } else {
                    ("a", 65)
                };
                let event = KeyEvent::from_legacy_key_code(
                    Some(key),
                    code,
                    KeyModifiers {
                        control: true,
                        ..Default::default()
                    },
                    KeyPlatform::Linux,
                );
                let result = keys
                    .dispatch(
                        &mut view,
                        "editor",
                        event,
                        Duration::from_secs(index as u64 + 1),
                        CommandGeometry::default(),
                    )
                    .unwrap();
                assert_eq!(json!(result.key.handled), row["handled"], "{name}");
            }
            _ => panic!("unknown fixture step {name}"),
        }
        let state = view.state();
        let selection = state.selection().main();
        assert_eq!(
            json!([selection.anchor(), selection.head()]),
            row["selection"],
            "{name}"
        );
        assert_eq!(json!(state.text().to_lines()), row["lines"], "{name}");
        let history = state.field(&HISTORY_FIELD).unwrap().unwrap();
        assert_eq!(json!(history.undo_depth()), row["undo"], "{name}");
        assert_eq!(json!(history.redo_depth()), row["redo"], "{name}");
        let draw = get_draw_selection_config(state);
        assert_eq!(
            json!({"cursorBlinkRate": draw.cursor_blink_rate, "drawRangeCursor": draw.draw_range_cursor,
            "iosSelectionHandles": draw.ios_selection_handles}),
            row["draw"],
            "{name}"
        );
        let layers: Vec<_> = layer_metadata(state)
            .into_iter()
            .map(|layer| layer.config.class)
            .collect();
        assert_eq!(json!(layers), row["layers"], "{name}");
        let highlights = highlighting_for_context(state, &[HighlightTag::new("keyword")], None);
        assert_eq!(
            json!(highlights != HighlightProperties::EMPTY),
            row["fallback"],
            "{name}"
        );
        let labels: Vec<_> = special_char_decorations(&view, false)
            .iter(0)
            .map(|range| {
                let Some(SpecialCharWidget::Character(special)) = range.value.widget_value() else {
                    panic!("expected control glyph");
                };
                String::from_utf16(&special_char_appearance(state, *special).description).unwrap()
            })
            .collect();
        assert_eq!(json!(labels), row["specials"], "{name}");
        assert_eq!(
            json!(std::mem::take(&mut *log.lock().unwrap())),
            row["logs"],
            "{name}"
        );
    }
}
