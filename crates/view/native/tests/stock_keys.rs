//! After building this test, run it from the root on a private X11 display:
//! `env -u WAYLAND_DISPLAY xvfb-run -a timeout 30s cargo test --locked --manifest-path crates/view/native/Cargo.toml --test stock_keys -- --ignored`
use codemirror_native_view::{NativeEditor, TextStyle};
use codemirror_rs::utf16::{
    EditorSelection, EditorState, TextInput,
    search::search_panel_open,
    setup::{basic_setup, minimal_setup},
    view::EditorView,
};
use gpui::{App, Application, Focusable, Keystroke, WindowOptions, prelude::*};

#[test]
#[ignore = "requires a private GPUI X11 display"]
fn focused_editor_receives_stock_keys_without_an_overlay() {
    Application::new_inaccessible(gpui_platform::current_platform(false)).run(|cx| {
        for (setup, has_search) in [(minimal_setup(), false), (basic_setup(), true)] {
            let doc = [u16::from(b'x')];
            let state = EditorState::new_with_extensions(
                TextInput::Units(&doc),
                EditorSelection::single(0, 0),
                setup,
            )
            .unwrap();
            let handle = cx
                .open_window(WindowOptions::default(), |w, cx| {
                    let style = TextStyle {
                        family: "DejaVu Sans Mono".into(),
                        size: 16.,
                        line_height: 24.,
                    };
                    let editor =
                        cx.new(|cx| NativeEditor::new(EditorView::new(state), style, w, cx));
                    editor.read(cx).focus_handle(cx).focus(w, cx);
                    editor
                })
                .unwrap();
            let editor = handle.entity(cx).unwrap();
            let press = |key, cx: &mut App| {
                cx.update_window(handle.into(), |_, w, cx| {
                    assert!(editor.read(cx).focus_handle(cx).is_focused(w));
                    w.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
                })
                .unwrap();
            };
            press("right", cx);
            assert_eq!(editor.read(cx).view.state().selection().main().head(), 1);
            press("backspace", cx);
            assert!(editor.read(cx).view.state().text().is_empty());
            press("ctrl-z", cx);
            assert_eq!(editor.read(cx).view.state().text().to_units(), doc);
            if has_search {
                assert!(!search_panel_open(editor.read(cx).view.state()));
                press("f3", cx);
                assert!(search_panel_open(editor.read(cx).view.state()));
            }
        }
        // X11 starts its event loop after the launch callback returns.
        cx.spawn(async |cx| cx.update(|cx| cx.quit())).detach();
    });
}
