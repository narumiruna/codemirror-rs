use codemirror_rs::{
    EditorState, Extension, Precedence, Transaction,
    language::{
        HighlightPaintRoot,
        fold::{code_folding, fold_effect, fold_placeholder},
    },
    theme_one_dark::{
        Color, ViewColorProperty, ViewColorRole, fold_placeholder_frame,
        fold_placeholder_frame_in_root, mount_highlight_root, one_dark_theme, override_view_color,
    },
};
use serde_json::Value;

fn css(color: Color) -> String {
    let [r, g, b, a] = color.rgba32().to_be_bytes();
    match a {
        255 => format!("rgb({r}, {g}, {b})"),
        0 => format!("rgba({r}, {g}, {b}, 0)"),
        _ => panic!("unexpected alpha {a}"),
    }
}

#[test]
fn folded_placeholders_share_stock_module_order() {
    let theme = one_dark_theme().with_precedence(Precedence::Lowest);
    let folding = code_folding();
    let open = |root: &mut HighlightPaintRoot<'static>, layers: [Extension; 2]| {
        let mut state = EditorState::with_extensions("abc", Extension::group(layers)).unwrap();
        state
            .update(Transaction::default().with_effects([fold_effect().of(1..3)]))
            .unwrap();
        mount_highlight_root(root, &state);
        state
    };
    let paint = |root: &HighlightPaintRoot<'_>, state: &EditorState| {
        assert_eq!(state.text().as_str(), "abc");
        assert_eq!(fold_placeholder(state, &(1..3)).unwrap().text.as_ref(), "…");
        let frame = fold_placeholder_frame_in_root(root, state);
        [
            css(frame.surface.background),
            css(frame.surface.foreground),
            format!("{}px", frame.edges[0].map_or(0, |edge| edge.width_px)),
        ]
    };
    let mut root = HighlightPaintRoot::default();
    let a = open(&mut root, [theme.clone(), folding.clone()]);
    let mut actual = vec![vec![paint(&root, &a)]];
    let b = open(&mut root, [folding.clone(), theme.clone()]);
    actual.push(vec![paint(&root, &a), paint(&root, &b)]);
    drop(b);
    actual.push(vec![paint(&root, &a)]);
    let mut isolated = HighlightPaintRoot::default();
    let c = open(&mut isolated, [theme, folding]);
    actual.push(vec![paint(&root, &a), paint(&isolated, &c)]);

    let expected: Vec<Vec<[String; 3]>> = include_str!("fixtures/one_dark_fold_root_browser.jsonl")
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            ["a", "b", "c"]
                .into_iter()
                .filter(|id| !row[id].is_null())
                .map(|id| serde_json::from_value(row[id].clone()).unwrap())
                .collect()
        })
        .collect();
    for (i, (native, browser)) in actual.iter().zip(&expected).enumerate() {
        println!("step {i}: native {native:?}, Chromium {browser:?}");
    }
    assert_eq!(actual, expected);
    // The state-only query still uses A's local extension order.
    assert!(fold_placeholder_frame(&a).edges.iter().all(Option::is_none));
}

#[test]
fn fold_theme_and_typed_overrides_are_scoped_to_the_installing_editor() {
    let custom = Color::from_rgba32(0x2468_acff);
    let themed = EditorState::with_extensions(
        "abc",
        Extension::group([
            override_view_color(
                ViewColorRole::FoldPlaceholder,
                ViewColorProperty::Foreground,
                custom,
            ),
            one_dark_theme(),
            code_folding(),
        ]),
    )
    .unwrap();
    let stock = EditorState::with_extensions("abc", code_folding()).unwrap();
    let mut root = HighlightPaintRoot::default();
    mount_highlight_root(&mut root, &themed);
    mount_highlight_root(&mut root, &stock);

    let themed_frame = fold_placeholder_frame_in_root(&root, &themed);
    assert_eq!(themed_frame.surface.foreground, custom);
    assert!(themed_frame.edges.iter().all(Option::is_none));
    assert_eq!(
        fold_placeholder_frame_in_root(&root, &stock),
        fold_placeholder_frame(&stock)
    );
}
