use codemirror_rs::utf16::{
    Compartment, EditorSelection, EditorState, Extension, Text, TextInput, TransactionSpec,
    setup::{basic_setup, minimal_setup},
    view::{
        EditorView,
        events::HostEvent,
        keymap::KeyModifiers,
        selection_layers::{
            CrosshairInput, CrosshairModifier, RectangleHit, RectangleStartEvent,
            RectangularSelection, crosshair_cursor_active,
        },
    },
};
use serde_json::{Value, json};

#[test]
fn basic_setup_installs_a_lossless_rectangle_and_alt_crosshair() {
    let doc = Text::from_lines(&[
        &[97, 0xd83d, 0xde00, 98, 98, 98],
        &[99, 0xd800, 120, 121],
        &[101, 110, 100],
    ])
    .unwrap();
    let slot = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        slot.of(minimal_setup()),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let mut drag: Option<RectangularSelection> = None;
    for line in include_str!("fixtures/setup_utf16_pointer.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let action = &row["action"];
        let ty = action["type"].as_str().unwrap();
        if ty == "setup" {
            let setup = match action["value"].as_str().unwrap() {
                "minimal" => minimal_setup(),
                "basic" => basic_setup(),
                "repeated" => Extension::group([basic_setup(), basic_setup()]),
                other => panic!("unknown setup {other}"),
            };
            view.dispatch(&[TransactionSpec {
                effects: &[slot.reconfigure(setup)],
                ..Default::default()
            }])
            .unwrap();
        } else {
            let input = CrosshairInput {
                key: matches!(ty, "keydown" | "keyup").then_some(CrosshairModifier::Alt),
                modifiers: KeyModifiers {
                    alt: action["alt"].as_bool().unwrap(),
                    ..Default::default()
                },
            };
            let mut event = HostEvent::new(ty, &input, true, false);
            assert!(!view.run_host_event(&mut event, |_| false));
            assert!(!event.default_prevented());
            if ty == "mouseup" {
                drag = None;
            } else if let Some(at) = action["at"].as_u64() {
                let hit = RectangleHit {
                    position: at as usize,
                    line_end_column: None,
                };
                if ty == "mousedown" {
                    drag = RectangularSelection::start(
                        view.state(),
                        RectangleStartEvent {
                            button: 0,
                            modifiers: input.modifiers,
                        },
                        hit,
                    )
                    .unwrap();
                    assert!(drag.is_some());
                }
                if let Some(drag) = &drag {
                    let selected = drag.selection(view.state(), Some(hit), false).unwrap();
                    view.dispatch(&[TransactionSpec {
                        selection: Some(&selected),
                        ..Default::default()
                    }])
                    .unwrap();
                }
            }
        }
        let selected = view.state().selection();
        let ranges = selected
            .ranges()
            .iter()
            .map(|r| [r.anchor(), r.head()])
            .collect::<Vec<_>>();
        let name = &row["step"];
        assert_eq!(json!(ranges), row["ranges"], "{name}");
        assert_eq!(json!(selected.main_index()), row["main"], "{name}");
        assert_eq!(
            json!(crosshair_cursor_active(&view)),
            row["crosshair"],
            "{name}"
        );
        assert_eq!(view.state().text(), &doc);
    }
}

#[test]
fn view_reset_ends_the_old_crosshair_and_minimal_setup_has_no_rectangle() {
    let doc = Text::from_units(&[97, 0xd800, 98]).unwrap();
    let create = |ext| {
        EditorState::new_with_extensions(TextInput::Text(&doc), EditorSelection::single(0, 0), ext)
            .unwrap()
    };
    let modifiers = KeyModifiers {
        alt: true,
        ..Default::default()
    };
    let minimal = create(minimal_setup());
    let hit = RectangleHit {
        position: 1,
        line_end_column: None,
    };
    assert!(
        RectangularSelection::start(
            &minimal,
            RectangleStartEvent {
                button: 0,
                modifiers
            },
            hit
        )
        .unwrap()
        .is_none()
    );
    let mut view = EditorView::new(create(basic_setup()));
    let input = CrosshairInput {
        key: Some(CrosshairModifier::Alt),
        modifiers,
    };
    view.run_host_event(&mut HostEvent::new("keydown", &input, true, true), |_| {
        panic!("pre-cancelled")
    });
    assert!(crosshair_cursor_active(&view));
    view.set_state(view.state().clone());
    assert!(!crosshair_cursor_active(&view));
}
