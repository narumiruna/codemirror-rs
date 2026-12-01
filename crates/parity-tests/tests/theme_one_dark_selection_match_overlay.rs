//! Compare stock selection-match fragments in Chromium and the native projections.

use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    search::{
        SearchPanelInput, SearchQuery, close_search_panel, extension, highlight_search_matches,
        open_search_panel, selection_match_decorations, selection_match_extension,
        set_search_query,
    },
    theme_one_dark::{
        Color, MatchOutline, MatchPaint, MatchPaintRole, Stroke, dark_appearance,
        dark_appearance_enabled, one_dark_theme, override_match_paint, selection_match_paint,
    },
    view::Viewport,
};
use serde_json::{Value, json};

fn rgba(color: Color) -> String {
    format!("{:08x}", color.rgba32())
}

#[test]
fn stock_selection_match_fill_yields_only_inside_find_marks() {
    let mut rows = include_str!("fixtures/one_dark_selection_match_overlay.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    assert_eq!(rows.clone().count(), 8);
    let doc = setup["doc"].as_str().unwrap();
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            extension(Default::default()),
            selection_match_extension(Default::default()),
            slot.of(one_dark_theme()),
        ]),
    )
    .unwrap();
    let selection = EditorSelection::from_utf16_json(&setup["selection"], state.text()).unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    let viewport = Viewport::complete(state.text());
    let host = override_match_paint(
        MatchPaintRole::SelectionMatch,
        MatchPaint {
            background: Some(Color::from_rgba32(0xc864_3280)),
            outline: Some(MatchOutline::Solid(Stroke {
                width_px: 2,
                color: Color::from_rgba32(0x0102_03ff),
            })),
        },
    );
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let theme = match name {
            "partial" | "exact" | "closed" => one_dark_theme(),
            "bare" | "removed" => Extension::default(),
            "dark-only" => dark_appearance(),
            "high-override" | "low-override" => Extension::group([
                one_dark_theme(),
                host.clone().with_precedence(if name == "high-override" {
                    Precedence::High
                } else {
                    Precedence::Low
                }),
            ]),
            _ => panic!("unexpected fixture row: {name}"),
        };
        let mut effects = vec![slot.reconfigure(theme)];
        if let Some(query) = row["query"].as_str() {
            if let Some(open) = open_search_panel(&state, SearchPanelInput::Missing) {
                state.update(open).unwrap();
            }
            effects.push(set_search_query(SearchQuery::from_input(
                query,
                Default::default(),
            )));
        } else if let Some(close) = close_search_panel(&state) {
            state.update(close).unwrap();
        }
        state
            .update(Transaction::default().with_effects(effects))
            .unwrap();
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        assert_eq!(dark_appearance_enabled(&state), row["dark"], "{name}");

        let find = highlight_search_matches(&state, &viewport).unwrap();
        let matches = selection_match_decorations(&state, &viewport).unwrap();
        let actual: Vec<_> = doc
            .char_indices()
            .filter_map(|(pos, ch)| {
                let find = find
                    .iter(0)
                    .find(|range| (range.from..range.to).contains(&pos))
                    .map(|range| match range.value.class() {
                        "cm-searchMatch" => "match",
                        "cm-searchMatch cm-searchMatch-selected" => "current",
                        class => panic!("unexpected Find mark: {class}"),
                    });
                let matched = matches.iter(0).any(|range| {
                    assert_eq!(range.value.class(), "cm-selectionMatch");
                    (range.from..range.to).contains(&pos)
                });
                let inside_find = matched && find.is_some();
                let selection = matched.then(|| {
                    let paint = selection_match_paint(&state, inside_find);
                    let outline = match paint.outline {
                        Some(MatchOutline::Solid(stroke)) => {
                            Some(json!([stroke.width_px, rgba(stroke.color)]))
                        }
                        _ => None,
                    };
                    json!({"background": paint.background.map(rgba), "outline": outline})
                });
                (find.is_some() || matched).then(|| {
                    json!({"at": doc[..pos].encode_utf16().count(), "text": ch.to_string(),
                        "find": find, "insideFind": inside_find, "selection": selection})
                })
            })
            .collect();
        assert_eq!(json!(actual), row["chars"], "{name}");
    }
}
