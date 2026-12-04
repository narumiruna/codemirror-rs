use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Transaction,
    language::HighlightPaintRoot,
    search::{self, SearchPanelInput, highlight_search_matches, open_search_panel},
    theme_one_dark::{
        Color, MatchOutline, MatchPaint, MatchPaintRole, dark_appearance_enabled,
        mount_highlight_root, one_dark_theme, override_match_paint, search_match_paint_in_root,
        update_highlight_root,
    },
    view::Viewport,
};
use serde_json::{Value, json};

fn open(root: &mut HighlightPaintRoot<'static>, styles: Extension) -> EditorState {
    let mut state = EditorState::with_extensions(
        "one one",
        Extension::group([search::extension(Default::default()), styles]),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(0, 3)))
        .unwrap();
    let open = open_search_panel(&state, SearchPanelInput::Missing).unwrap();
    state.update(open).unwrap();
    mount_highlight_root(root, &state);
    state
}

fn paint(root: &HighlightPaintRoot<'_>, state: &EditorState) -> Value {
    assert!(dark_appearance_enabled(state));
    assert_eq!(state.text().as_str(), "one one");
    assert_eq!(state.selection(), &EditorSelection::single(0, 3));
    let marks = highlight_search_matches(state, &Viewport::complete(state.text())).unwrap();
    let mut colors = marks.iter(0).map(|mark| {
        let selected = match mark.value.class() {
            "cm-searchMatch cm-searchMatch-selected" => true,
            "cm-searchMatch" => false,
            class => panic!("unexpected Find mark: {class}"),
        };
        let paint = search_match_paint_in_root(root, state, selected);
        let Some(MatchOutline::Solid(outline)) = paint.outline else {
            panic!("missing One Dark Find outline");
        };
        (
            selected,
            json!([
                paint.background.unwrap().rgba32(),
                outline.color.rgba32(),
                format!("{}px", outline.width_px)
            ]),
        )
    });
    let (true, selected) = colors.next().unwrap() else {
        panic!("missing selected Find mark");
    };
    let (false, ordinary) = colors.next().unwrap() else {
        panic!("missing ordinary Find mark");
    };
    assert!(colors.next().is_none());
    json!([selected, ordinary])
}

#[test]
fn selected_find_fill_uses_shared_order_without_changing_other_paint() {
    let host = override_match_paint(
        MatchPaintRole::SelectedSearchMatch,
        MatchPaint {
            background: Some(Color::from_rgba32(0x2468_acff)),
            outline: None,
        },
    );
    let theme = one_dark_theme();
    let host_first = Extension::group([host.clone(), theme.clone()]);
    let theme_first = Extension::group([theme.clone(), host]);
    let slot = Compartment::new();
    let mut root = HighlightPaintRoot::default();
    let mut a = open(&mut root, slot.of(host_first.clone()));
    let mut rows = include_str!("fixtures/one_dark_find_selected_root.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let mut check = |step: &str, actual: Value| {
        let mut expected = rows.next().unwrap();
        assert_eq!(
            expected.as_object_mut().unwrap().remove("step").unwrap(),
            step
        );
        assert_eq!(actual, expected, "{step}");
    };
    check("open", json!({"a": paint(&root, &a)}));
    let b = open(&mut root, theme_first.clone());
    check(
        "peer joins",
        json!({"a": paint(&root, &a), "b": paint(&root, &b)}),
    );
    drop(b);
    check("peer closes", json!({"a": paint(&root, &a)}));
    let mut isolated = HighlightPaintRoot::default();
    let c = open(&mut isolated, host_first.clone());
    check(
        "isolated root",
        json!({"a": paint(&root, &a), "c": paint(&isolated, &c)}),
    );
    let d = open(&mut root, theme);
    for styles in [theme_first, host_first] {
        let before = a.clone();
        a.update(Transaction::default().with_effects([slot.reconfigure(styles)]))
            .unwrap();
        update_highlight_root(&mut root, &before, &a);
    }
    check(
        "A remounts, host still scoped",
        json!({"a": paint(&root, &a), "d": paint(&root, &d)}),
    );
    assert!(rows.next().is_none());
}
