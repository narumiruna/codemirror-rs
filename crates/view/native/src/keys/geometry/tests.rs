use super::*;
use crate::layout::{Shaper, TextStyle};
use codemirror_rs::utf16::{
    EditorSelection, EditorState, Extension, TextInput, setup::minimal_setup,
    view::keymap::KeyPlatform,
};

fn editor(text: &str, head: usize, direction: Direction) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&text.encode_utf16().collect::<Vec<_>>()),
            EditorSelection::single(head, head),
            Extension::group([minimal_setup(), TEXT_DIRECTION.of(direction)]),
        )
        .unwrap(),
    )
}

fn press(keys: &mut CommandKeyDispatcher, view: &mut EditorView, frame: Option<&Frame>, key: &str) {
    let result = dispatch(
        keys,
        view,
        frame,
        KeyEvent::new(key, Default::default()),
        Duration::from_millis(1),
        None,
    );
    assert!(result.handled, "{key}");
}

#[test]
fn horizontal_arrows_and_backspace_use_real_utf16_clusters_without_a_frame() {
    let mut view = editor("a🦀b", 3, Direction::Ltr);
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    press(&mut keys, &mut view, None, "ArrowLeft");
    assert_eq!(view.state().selection().main().head(), 1);
    press(&mut keys, &mut view, None, "ArrowRight");
    assert_eq!(view.state().selection().main().head(), 3);
    press(&mut keys, &mut view, None, "Backspace");
    assert_eq!(view.state().selection().main().head(), 1);
    assert_eq!(view.state().text().to_units(), [0x61, 0x62]);
}

#[test]
fn left_arrow_follows_the_configured_rtl_base_direction() {
    let mut view = editor("אבג", 0, Direction::Rtl);
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    press(&mut keys, &mut view, None, "ArrowLeft");
    assert_eq!(view.state().selection().main().head(), 1);
}

fn shaper() -> Shaper {
    Shaper::new(TextStyle {
        family: "DejaVu Sans Mono".into(),
        size: 16.,
        line_height: 24.,
    })
}

#[test]
fn folds_query_the_joined_display_block_but_not_an_unmeasured_block() {
    use codemirror_rs::utf16::{
        UnitRange,
        view::decorations::{Decoration, DecorationSet},
    };

    let view = editor(&"x\ny\n".repeat(100), 0, Direction::Ltr);
    let state = view.state();
    let set = DecorationSet::new(
        state.text(),
        vec![UnitRange::new(
            1,
            2,
            Decoration::replace(None, Default::default()),
        )],
        false,
    )
    .unwrap();
    let frame = shaper()
        .build_window(state, std::sync::Arc::new(vec![set]), 60., 0.0..24., &[])
        .unwrap();
    assert_eq!(measured_block(&frame, 2).unwrap().range, 0..3);
    assert!(measured_block(&frame, state.text().len()).is_none());
}

#[test]
fn end_uses_the_measured_wrap_and_does_not_reuse_a_stale_frame() {
    let mut view = editor("abcdefghijklmnopqrstuvwxyz", 1, Direction::Ltr);
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let mut shaper = shaper();
    let frame = shaper.build(view.state(), &[], 60.).unwrap();
    let wrap = frame.content.rows()[1].start;
    assert!(1 < wrap && wrap < view.state().text().len());
    press(&mut keys, &mut view, Some(&frame), "End");
    let at_wrap = view.state().clone();
    assert_eq!(at_wrap.selection().main().head(), wrap);
    assert_eq!(at_wrap.selection().main().assoc(), Some(Assoc::Before));

    // The keymap still prevents the default action, but no command can use
    // the geometry from before the selection transaction.
    press(&mut keys, &mut view, Some(&frame), "End");
    assert!(view.state().same_snapshot(&at_wrap));
    let frame = shaper.build(view.state(), &[], 60.).unwrap();
    press(&mut keys, &mut view, Some(&frame), "End");
    assert_eq!(
        view.state().selection().main().head(),
        view.state().text().len()
    );
}
