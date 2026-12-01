//! Compare effective paint on native Find marks with the pinned browser replay.

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Compartment, EditorSelection, EditorState, Extension, Precedence,
    Transaction,
    search::{
        SearchPanelInput, SearchQuery, close_search_panel, extension, get_search_query,
        highlight_search_matches, open_search_panel, search_panel_open, set_search_query,
    },
    theme_one_dark::{
        Color, MatchOutline, MatchPaint, MatchPaintRole, Stroke, dark_appearance,
        dark_appearance_enabled, match_paint, one_dark, one_dark_highlighting, one_dark_theme,
        override_match_paint, search_match_paint,
    },
    view::Viewport,
};
use serde_json::{Value, json};

fn hex(color: Color) -> String {
    format!("{:08x}", color.rgba32())
}

fn stroke(width_px: u8, rgba: u32) -> MatchOutline {
    MatchOutline::Solid(Stroke {
        width_px,
        color: Color::from_rgba32(rgba),
    })
}

#[test]
fn stock_find_mark_paint_matches_pinned_chromium() {
    use MatchPaintRole::{SearchMatch, SelectedSearchMatch};

    let mut rows = include_str!("fixtures/one_dark_search_match_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    assert_eq!(rows.clone().count(), 14);
    let doc = setup["doc"].as_str().unwrap();
    let query = setup["query"].as_str().unwrap();
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            extension(Default::default()),
            ALLOW_MULTIPLE_SELECTIONS.of(true),
            slot.of(Extension::default()),
        ]),
    )
    .unwrap();
    let selection = EditorSelection::from_utf16_json(&setup["selection"], state.text()).unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    state
        .update(open_search_panel(&state, SearchPanelInput::Missing).unwrap())
        .unwrap();
    state
        .update(
            Transaction::default().with_effects([set_search_query(SearchQuery::from_input(
                query,
                Default::default(),
            ))]),
        )
        .unwrap();

    let general = override_match_paint(
        SearchMatch,
        MatchPaint {
            background: Some(Color::from_rgba32(0x2448_6c80)),
            outline: Some(stroke(2, 0x8e40_1cff)),
        },
    );
    let selected = override_match_paint(
        SelectedSearchMatch,
        MatchPaint {
            background: Some(Color::from_rgba32(0)),
            outline: Some(MatchOutline::Hidden),
        },
    );
    let outline_only = override_match_paint(
        SearchMatch,
        MatchPaint {
            outline: Some(stroke(3, 0x1564_49ff)),
            ..MatchPaint::default()
        },
    );

    let viewport = Viewport::complete(state.text());
    for row in rows {
        let step = row["step"].as_str().unwrap();
        let applied = match step {
            "light" | "removed" => Extension::default(),
            "highlight-only" => one_dark_highlighting(),
            "dark" => dark_appearance(),
            "theme" | "closed" | "reopened" => one_dark_theme(),
            "combined" => one_dark(),
            "theme-general-high" | "theme-general-low" => Extension::group([
                one_dark_theme(),
                general
                    .clone()
                    .with_precedence(if step == "theme-general-high" {
                        Precedence::High
                    } else {
                        Precedence::Low
                    }),
            ]),
            "selected-reset-low" | "selected-reset-high" => Extension::group([
                general.clone().with_precedence(Precedence::High),
                one_dark_theme(),
                selected
                    .clone()
                    .with_precedence(if step == "selected-reset-high" {
                        Precedence::High
                    } else {
                        Precedence::Low
                    }),
            ]),
            "dark-with-general" => Extension::group([dark_appearance(), general.clone()]),
            "light-outline-only" => outline_only.clone(),
            _ => panic!("unexpected row: {step}"),
        };
        match step {
            "closed" => state.update(close_search_panel(&state).unwrap()).unwrap(),
            "reopened" => state
                .update(open_search_panel(&state, SearchPanelInput::Missing).unwrap())
                .unwrap(),
            _ => (),
        };
        state
            .update(Transaction::default().with_effects([slot.reconfigure(applied)]))
            .unwrap();
        assert_eq!(state.text().as_str(), doc, "{step}");
        assert_eq!(state.selection(), &selection, "{step}");
        assert_eq!(get_search_query(&state).search(), query, "{step}");
        assert_eq!(search_panel_open(&state), row["open"], "{step}");
        assert_eq!(dark_appearance_enabled(&state), row["dark"], "{step}");
        if matches!(step, "light" | "dark" | "highlight-only" | "removed") {
            for role in [SearchMatch, SelectedSearchMatch] {
                assert_eq!(match_paint(&state, role), MatchPaint::default(), "{step}");
            }
        }

        let find = highlight_search_matches(&state, &viewport).unwrap();
        let actual: Vec<_> = find
            .iter(0)
            .map(|range| {
                let selected = match range.value.class() {
                    "cm-searchMatch" => false,
                    "cm-searchMatch cm-searchMatch-selected" => true,
                    class => panic!("unexpected Find mark: {class}"),
                };
                let paint = search_match_paint(&state, selected);
                if selected && step.starts_with("selected-reset") {
                    assert_eq!(paint.outline, Some(MatchOutline::Hidden), "{step}");
                }
                let outline = match paint.outline {
                    Some(MatchOutline::Solid(stroke)) => {
                        Some(json!([stroke.width_px, hex(stroke.color)]))
                    }
                    _ => None,
                };
                json!({"from": doc[..range.from].encode_utf16().count(),
                    "to": doc[..range.to].encode_utf16().count(),
                    "selected": selected, "background": paint.background.map(hex), "outline": outline})
            })
            .collect();
        assert_eq!(json!(actual), row["marks"], "{step}");
    }
}
