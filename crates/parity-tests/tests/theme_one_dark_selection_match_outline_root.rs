use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Transaction,
    language::HighlightPaintRoot,
    search::{
        SearchPanelInput, SearchQuery, extension, highlight_search_matches, open_search_panel,
        selection_match_decorations, selection_match_extension, set_search_query,
    },
    theme_one_dark::{
        Color, MatchOutline, MatchPaint, MatchPaintRole, Stroke, match_paint, mount_highlight_root,
        one_dark_theme, override_match_paint, selection_match_paint, selection_match_paint_in_root,
        update_highlight_root,
    },
    view::Viewport,
};
use serde_json::{Value, json};

const SOLID: MatchOutline = MatchOutline::Solid(Stroke {
    width_px: 2,
    color: Color::from_rgba32(0x2468_ac80),
});

fn open(root: &mut HighlightPaintRoot<'static>, styles: Extension, setup: &Value) -> EditorState {
    let mut state = EditorState::with_extensions(
        setup["doc"].as_str().unwrap(),
        Extension::group([
            extension(Default::default()),
            selection_match_extension(Default::default()),
            styles,
        ]),
    )
    .unwrap();
    let selection = EditorSelection::from_utf16_json(
        &json!({"ranges": [setup["selection"]], "main": 0}),
        state.text(),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(selection))
        .unwrap();
    let panel = open_search_panel(&state, SearchPanelInput::Missing).unwrap();
    state.update(panel).unwrap();
    state
        .update(
            Transaction::default().with_effects([set_search_query(SearchQuery::from_input(
                setup["query"].as_str().unwrap(),
                Default::default(),
            ))]),
        )
        .unwrap();
    mount_highlight_root(root, &state);
    state
}

fn fragments(root: &HighlightPaintRoot<'_>, state: &EditorState) -> Value {
    let doc = state.text().as_str();
    let viewport = Viewport::complete(state.text());
    let find = highlight_search_matches(state, &viewport).unwrap();
    let matches = selection_match_decorations(state, &viewport).unwrap();
    let mut samples = Vec::new();
    for mark in matches.iter(0) {
        assert_eq!(mark.value.class(), "cm-selectionMatch");
        let mut boundaries: Vec<_> = find
            .iter(mark.from)
            .take_while(|range| range.from < mark.to)
            .flat_map(|range| [range.from, range.to])
            .filter(|edge| mark.from < *edge && *edge < mark.to)
            .collect();
        boundaries.extend([mark.from, mark.to]);
        boundaries.sort_unstable();
        boundaries.dedup();
        for pair in boundaries.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            let inside_find = find
                .iter(from)
                .any(|range| range.from <= from && to <= range.to);
            let paint = selection_match_paint_in_root(root, state, inside_find);
            let outline = match paint.outline {
                Some(MatchOutline::Solid(stroke)) => {
                    Some([u32::from(stroke.width_px), stroke.color.rgba32()])
                }
                _ => None,
            };
            samples.push(json!([
                doc[..from].encode_utf16().count(),
                &doc[from..to],
                inside_find,
                paint.background.unwrap().rgba32(),
                outline,
            ]));
        }
    }
    json!(samples)
}

#[test]
fn selection_match_outline_solid_first() {
    replay("solid first", SOLID, MatchOutline::Hidden);
}

#[test]
fn selection_match_outline_hidden_first() {
    replay("hidden first", MatchOutline::Hidden, SOLID);
}

fn replay(order: &str, first_outline: MatchOutline, second_outline: MatchOutline) {
    let mut fixture = include_str!("fixtures/one_dark_selection_match_outline_root.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = fixture.next().unwrap();
    let mut rows = fixture.filter(|row| row["order"] == order);
    let mut check = |step: &str, actual: Value| {
        let mut row = rows.next().unwrap();
        assert_eq!(row["step"], step);
        let fields = row.as_object_mut().unwrap();
        fields.remove("order");
        fields.remove("step");
        assert_eq!(actual, row, "{order}: {step}");
    };

    let theme = one_dark_theme();
    let declare = |outline| {
        override_match_paint(
            MatchPaintRole::SelectionMatch,
            MatchPaint {
                background: None,
                outline: Some(outline),
            },
        )
    };
    let first = declare(first_outline);
    let second = declare(second_outline);
    let (solid, hidden) = if first_outline == SOLID {
        (first.clone(), second.clone())
    } else {
        (second.clone(), first.clone())
    };
    let first_order = Extension::group([first.clone(), second.clone(), theme.clone()]);
    let second_order = Extension::group([second, first, theme.clone()]);
    let slot = Compartment::new();
    let mut root = HighlightPaintRoot::default();
    let mut a = open(&mut root, slot.of(first_order.clone()), &setup);
    let selection = a.selection().clone();
    check("opens", json!({"a": fragments(&root, &a)}));
    let b = open(&mut root, second_order.clone(), &setup);
    check(
        "peer joins",
        json!({"a": fragments(&root, &a), "b": fragments(&root, &b)}),
    );
    drop(b);
    check("peer closes", json!({"a": fragments(&root, &a)}));
    assert_eq!(
        match_paint(&a, MatchPaintRole::SelectionMatch).outline,
        Some(first_outline)
    );
    assert_eq!(selection_match_paint(&a, true).outline, Some(first_outline));

    let mut isolated = HighlightPaintRoot::default();
    let c = open(&mut isolated, first_order.clone(), &setup);
    check(
        "independent root",
        json!({"a": fragments(&root, &a), "c": fragments(&isolated, &c)}),
    );
    let d = open(&mut root, Extension::group([theme.clone(), solid]), &setup);
    check(
        "solid still scoped",
        json!({"a": fragments(&root, &a), "d": fragments(&root, &d)}),
    );
    let remount = |a: &mut EditorState, root: &mut HighlightPaintRoot<'static>, styles| {
        let before = a.clone();
        a.update(Transaction::default().with_effects([slot.reconfigure(styles)]))
            .unwrap();
        assert_eq!(a.selection(), &selection);
        assert_eq!(a.text().as_str(), setup["doc"].as_str().unwrap());
        update_highlight_root(root, &before, a);
    };
    for styles in [second_order, first_order] {
        remount(&mut a, &mut root, styles);
    }
    check(
        "A remounts",
        json!({"a": fragments(&root, &a), "d": fragments(&root, &d)}),
    );
    remount(&mut a, &mut root, Extension::group([theme.clone(), hidden]));
    check(
        "A retains reset",
        json!({"a": fragments(&root, &a), "d": fragments(&root, &d)}),
    );
    assert_eq!(
        selection_match_paint_in_root(&root, &a, true).outline,
        Some(MatchOutline::Hidden)
    );
    remount(&mut a, &mut root, theme);
    check("A drops overrides", json!({"a": fragments(&root, &a)}));
    assert_eq!(selection_match_paint_in_root(&root, &a, true).outline, None);
    assert!(rows.next().is_none());
}
