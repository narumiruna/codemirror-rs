use codemirror_language::HighlightPaintRoot;
use codemirror_state::utf16::{
    Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
};
use codemirror_theme_one_dark::{
    Color, FocusOutline, Stroke,
    theme_one_dark::utf16::{
        editor_focus_outline, editor_focus_outline_in_root, mount_highlight_root, one_dark_theme,
        override_editor_focus_outline, update_highlight_root,
    },
};

const DOC: &str = "🦀 needle\nnext";
const DOTTED: FocusOutline = FocusOutline::Dotted(Stroke {
    width_px: 3,
    color: Color::from_rgba32(0xffd3_6bff),
});
const SOLID: FocusOutline = FocusOutline::Solid(Stroke {
    width_px: 2,
    color: Color::from_rgba32(0x9bc7_ffff),
});

fn open(extension: Extension) -> EditorState {
    let units: Vec<u16> = DOC.encode_utf16().collect();
    EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(6, 2),
        extension,
    )
    .unwrap()
}

fn wire(outline: FocusOutline) -> String {
    let (name, stroke) = match outline {
        FocusOutline::Hidden => return "-".into(),
        FocusOutline::Dotted(stroke) => ("dotted", stroke),
        FocusOutline::Solid(stroke) => ("solid", stroke),
    };
    format!("{name}:{}:{:08x}", stroke.width_px, stroke.color.rgba32())
}

#[test]
fn focus_outline_uses_pinned_mounted_order_without_leaking_to_peers() {
    let mut rows = include_str!("fixtures/root_focus_outline.tsv").lines();
    let mut check = |step: &str, samples: &[FocusOutline]| {
        let expect = rows.next().unwrap().split('\t').collect::<Vec<_>>();
        assert_eq!(expect[0], step);
        assert_eq!(
            samples.iter().copied().map(wire).collect::<Vec<_>>(),
            expect[1..],
            "{step}"
        );
    };
    let dotted = override_editor_focus_outline(DOTTED);
    let solid = override_editor_focus_outline(SOLID);
    let hidden = override_editor_focus_outline(FocusOutline::Hidden);
    let theme = one_dark_theme();
    let slot = Compartment::new();
    let mut a = open(slot.of(Extension::group([
        theme.clone(),
        dotted.clone(),
        solid.clone(),
    ])));
    let mut root = Default::default();
    mount_highlight_root(&mut root, &a);
    let paint = |root: &HighlightPaintRoot<'_>, state: &EditorState| {
        editor_focus_outline_in_root(root, state, true)
    };
    check("initial", &[paint(&root, &a)]);
    {
        let b = open(Extension::group([solid.clone(), dotted.clone()]));
        mount_highlight_root(&mut root, &b);
        assert_eq!(editor_focus_outline(&a, true), DOTTED);
        check(
            "peer reverses declarations",
            &[
                paint(&root, &a),
                paint(&root, &b),
                editor_focus_outline_in_root(&root, &a, false),
            ],
        );
        let c = open(Extension::group([dotted.clone(), solid.clone()]));
        let mut isolated = Default::default();
        mount_highlight_root(&mut isolated, &c);
        check("separate root", &[paint(&isolated, &c)]);
        let bare = open(Extension::default());
        mount_highlight_root(&mut root, &bare);
        check("declarations do not leak", &[paint(&root, &bare)]);
    }
    check("after peer closes", &[paint(&root, &a)]);
    let original_text = a.text().clone();
    let original_selection = a.selection().clone();
    for (step, layers) in [
        (
            "explicit hidden",
            vec![hidden, theme.clone(), dotted.clone()],
        ),
        ("removed", vec![theme]),
        ("remounted", vec![solid, dotted]),
    ] {
        let before = a.clone();
        a = before
            .prepare_transaction(&[TransactionSpec {
                effects: &[slot.reconfigure(Extension::group(layers))],
                ..TransactionSpec::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        update_highlight_root(&mut root, &before, &a);
        assert_eq!(a.text(), &original_text);
        assert_eq!(a.selection(), &original_selection);
        check(step, &[paint(&root, &a)]);
    }
    assert!(rows.next().is_none());
}
