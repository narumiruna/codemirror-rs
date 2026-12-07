use super::{geometry, key_name};
use codemirror_rs::utf16::{
    EditorSelection, EditorState, Extension, TextInput,
    command_keys::CommandKeyDispatcher,
    search::search_panel_open,
    setup::{basic_setup, minimal_setup},
    view::{
        EditorView,
        keymap::{KeyEvent, KeyModifiers, KeyPlatform},
    },
};
use std::time::Duration;

fn editor(setup: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&"abc".encode_utf16().collect::<Vec<_>>()),
            EditorSelection::single(0, 0),
            setup,
        )
        .unwrap(),
    )
}

fn press(
    view: &mut EditorView,
    dispatcher: &mut CommandKeyDispatcher,
    gpui_key: &str,
    control: bool,
) -> bool {
    geometry::dispatch(
        dispatcher,
        view,
        None,
        KeyEvent::new(
            &key_name(gpui_key),
            KeyModifiers {
                control,
                ..Default::default()
            },
        ),
        Duration::ZERO,
        None,
    )
    .handled
}

#[test]
fn stock_bindings_move_delete_and_undo_without_an_overlay() {
    for setup in [minimal_setup(), basic_setup()] {
        let mut view = editor(setup);
        let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
        assert!(press(&mut view, &mut keys, "right", false));
        assert_eq!(view.state().selection().main().head(), 1);
        assert!(press(&mut view, &mut keys, "backspace", false));
        assert_eq!(view.state().text().to_units(), [98, 99]);
        assert!(press(&mut view, &mut keys, "z", true));
        assert_eq!(view.state().text().to_units(), [97, 98, 99]);
    }
}

#[test]
fn composition_leaves_editing_to_the_ime_but_keeps_native_handlers() {
    use super::{Keys, NativeCommand};
    use codemirror_rs::utf16::view::keymap::{KeyBinding, keymap_input};
    let native = keymap_input(vec![KeyBinding::new("F1", NativeCommand::new(|_| true))]);
    let mut view = editor(Extension::group([minimal_setup(), native]));
    let mut keys = Keys::new();
    let mut composing = |name| {
        keys.dispatch(
            &mut view,
            None,
            KeyEvent::new(name, Default::default()),
            Duration::ZERO,
            true,
            None,
        )
        .handled
    };
    assert!(!composing("ArrowRight"));
    assert!(composing("F1"));
    assert_eq!(view.state().selection().main().head(), 0);
}

#[test]
fn gpui_function_keys_reach_stock_search() {
    for n in 1..=24 {
        assert_eq!(key_name(&format!("f{n}")), format!("F{n}"));
    }
    for literal in ["f", "f0", "f25", "f01", "format", "F3"] {
        assert_eq!(key_name(literal), literal);
    }
    let mut view = editor(basic_setup());
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    assert!(!search_panel_open(view.state()));
    assert!(press(&mut view, &mut keys, "f3", false));
    assert!(search_panel_open(view.state()));
}
