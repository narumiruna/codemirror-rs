use codemirror_language::HighlightPaintRoot;
use codemirror_state::{EditorState, Extension, utf16 as unit};
use codemirror_theme_one_dark::{
    Color, EditorSurfaceColors, editor_surface_colors_in_root, mount_highlight_root,
    override_editor_surface, tooltip_surface_colors, tooltip_surface_colors_in_root, utf16,
};

const RED: Color = Color::from_rgba32(0xbd3355ff);
const GREEN: Color = Color::from_rgba32(0x19834aff);
const BLACK: Color = Color::from_rgba32(0x000000ff);
fn surface(color: Color) -> EditorSurfaceColors {
    EditorSurfaceColors {
        foreground: Some(color),
        background: None,
    }
}

// The light-peer frames in host-probes/x11/theme use the same two modules in
// opposing orders. A tooltip without its own declaration inherits the winner
// on its actual editor, not the local winner or the host fallback.
#[test]
fn light_tooltip_inherits_the_mounted_editor_color_not_its_local_order() {
    let [a, b] = [RED, GREEN].map(|c| override_editor_surface(surface(c)));
    let open = |ext| EditorState::with_extensions("text", ext).unwrap();
    let state = open(Extension::group([a.clone(), b.clone()]));
    let mut root = HighlightPaintRoot::default();
    mount_highlight_root(&mut root, &state);
    mount_highlight_root(&mut root, &open(Extension::group([b, a])));
    assert_eq!(
        editor_surface_colors_in_root(&root, &state).foreground,
        Some(GREEN)
    );
    assert_eq!(tooltip_surface_colors(&state, BLACK).foreground, RED);
    assert_eq!(
        tooltip_surface_colors_in_root(&root, &state, BLACK).foreground,
        GREEN
    );
    assert_eq!(
        tooltip_surface_colors_in_root(&root, &open(Extension::default()), BLACK).foreground,
        BLACK
    );
}

#[test]
fn lossless_light_tooltip_follows_the_same_inheritance_without_editing_text() {
    let [a, b] = [RED, GREEN].map(|c| utf16::override_editor_surface(surface(c)));
    let open = |ext| {
        unit::EditorState::new_with_extensions(
            unit::TextInput::Units(&[0xd800]),
            unit::EditorSelection::single(1, 1),
            ext,
        )
        .unwrap()
    };
    let state = open(unit::Extension::group([a.clone(), b.clone()]));
    let mut root = HighlightPaintRoot::default();
    utf16::mount_highlight_root(&mut root, &state);
    utf16::mount_highlight_root(&mut root, &open(unit::Extension::group([b, a])));
    assert_eq!(utf16::tooltip_surface_colors(&state, BLACK).foreground, RED);
    assert_eq!(
        utf16::tooltip_surface_colors_in_root(&root, &state, BLACK).foreground,
        GREEN
    );
    assert_eq!(state.text().to_units(), [0xd800]);
}
