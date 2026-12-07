use codemirror_language::HighlightPaintRoot;
use codemirror_state::{EditorState, Extension};
use codemirror_theme_one_dark::{
    Color,
    ViewColorProperty::{Background, Foreground},
    ViewColorRole::{ActiveLineGutter, BottomPanel, TopPanel},
    gutter_style_in_root, mount_highlight_root, one_dark_theme, override_view_color, panel_style,
    panel_style_in_root,
};
use codemirror_view::{gutters::GutterSide, panels::PanelPlacement};

// Same two definitions as the Chromium/X11 theme scene. The lossless scene
// samples these five colors in actual panels and a line-number cell.
const A: [u32; 5] = [0xf4efdc, 0x30281f, 0xd4f3ce, 0x183319, 0xff8f93];
const B: [u32; 5] = [0xd1eaff, 0x163d6a, 0xffbbed, 0x481032, 0x67ccaa];
fn placed(rgb: [u32; 5]) -> Extension {
    Extension::group(
        [
            (TopPanel, Foreground),
            (TopPanel, Background),
            (BottomPanel, Foreground),
            (BottomPanel, Background),
            (ActiveLineGutter, Foreground),
        ]
        .into_iter()
        .zip(rgb)
        .map(|((role, property), rgb)| {
            override_view_color(role, property, Color::from_rgba32(rgb << 8 | 255))
        }),
    )
}
fn paint(root: &HighlightPaintRoot<'_>, state: &EditorState) -> [u32; 5] {
    let top = panel_style_in_root(root, state, PanelPlacement::Top);
    let bottom = panel_style_in_root(root, state, PanelPlacement::Bottom);
    [
        top.foreground,
        top.background,
        bottom.foreground,
        bottom.background,
        gutter_style_in_root(root, state, GutterSide::Before)
            .active_line
            .foreground,
    ]
    .map(|c| c.rgba32() >> 8)
}
#[test]
fn peer_reverses_placed_surface_and_cell_colors_without_changing_local_specificity() {
    let [a, b] = [A, B].map(placed);
    let open = |ext| EditorState::with_extensions("doc", ext).unwrap();
    let state = open(Extension::group([one_dark_theme(), a.clone(), b.clone()]));
    let mut root = HighlightPaintRoot::default();
    mount_highlight_root(&mut root, &state);
    assert_eq!(paint(&root, &state), A);
    mount_highlight_root(&mut root, &open(Extension::group([b, a])));
    assert_eq!(paint(&root, &state), B);
    assert_eq!(
        panel_style(&state, PanelPlacement::Top).foreground.rgba32() >> 8,
        A[0]
    );
    assert_eq!(
        paint(&root, &open(Extension::default())),
        [0, 0xf5f5f5, 0, 0xf5f5f5, 0x6c6c6c]
    );
}
