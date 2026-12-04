use codemirror_rs::{
    EditorSelection, EditorState, Extension, Precedence, Transaction,
    autocomplete::completion_paint_extension,
    language::HighlightPaintRoot,
    search::{
        self, SearchOptions, SearchPanelInput, SearchQuery, highlight_search_matches,
        open_search_panel, selection_match_decorations, selection_match_extension,
        set_search_query,
    },
    theme_one_dark::{
        Color, MatchOutline, MatchPaint, SurfaceStyle, completion_selection_colors_in_root,
        mount_highlight_root, one_dark_theme, search_match_paint_in_root,
        selection_match_paint_in_root, tooltip_style_in_root, tooltip_surface_colors_in_root,
    },
    view::{
        Viewport,
        tooltips::{SHOW_TOOLTIP, Tooltip},
    },
};
use serde_json::{Value, json};

const DOC: &str = "one one\nx one y\nabc\ndef";

fn open(root: &mut HighlightPaintRoot<'static>, theme_first: bool) -> EditorState {
    let theme = one_dark_theme().with_precedence(Precedence::Lowest);
    let tip = |pos| {
        let mut tip = Tooltip::new(pos);
        tip.arrow = true;
        SHOW_TOOLTIP.of(Some(tip))
    };
    let stock = Extension::group([
        search::extension(Default::default()),
        selection_match_extension(Default::default()),
        tip(DOC.len()),
        tip(3),
        completion_paint_extension(),
    ]);
    let extensions = if theme_first {
        [theme, stock]
    } else {
        [stock, theme]
    };
    let mut state = EditorState::with_extensions(DOC, Extension::group(extensions)).unwrap();
    state
        .update(Transaction::default().with_selection(EditorSelection::single(0, 3)))
        .unwrap();
    let open = open_search_panel(&state, SearchPanelInput::Missing).unwrap();
    state.update(open).unwrap();
    let query = SearchQuery::new(
        "^one|one$",
        SearchOptions {
            regexp: true,
            ..SearchOptions::default()
        },
    )
    .unwrap();
    state
        .update(Transaction::default().with_effects([set_search_query(query)]))
        .unwrap();
    let viewport = Viewport::complete(state.text());
    assert_eq!(
        highlight_search_matches(&state, &viewport)
            .unwrap()
            .iter(0)
            .count(),
        2
    );
    assert_eq!(
        selection_match_decorations(&state, &viewport)
            .unwrap()
            .iter(0)
            .count(),
        2
    );
    mount_highlight_root(root, &state);
    state
}

fn paint(root: &HighlightPaintRoot<'_>, state: &EditorState) -> Value {
    let mark = |paint: MatchPaint| {
        let Some(MatchOutline::Solid(outline)) = paint.outline else {
            panic!("missing Find outline");
        };
        json!([
            paint.background.unwrap().rgba32(),
            outline.color.rgba32(),
            format!("{}px", outline.width_px)
        ])
    };
    let surface = |style: SurfaceStyle| [style.background.rgba32(), style.foreground.rgba32()];
    let tooltip = tooltip_surface_colors_in_root(root, state, Color::from_rgba32(0x0000_00ff));
    let style = tooltip_style_in_root(root, state);
    assert_eq!(style.background, tooltip.background);
    json!({
        "find": mark(search_match_paint_in_root(root, state, false)),
        "current": mark(search_match_paint_in_root(root, state, true)),
        "selection": selection_match_paint_in_root(root, state, false).background.unwrap().rgba32(),
        "nested": selection_match_paint_in_root(root, state, true).background.unwrap().rgba32(),
        "tooltip": surface(tooltip),
        "tooltipBorder": format!("{}px", style.border.map_or(0, |stroke| stroke.width_px)),
        "above": [style.arrow_before.top.rgba32(), style.arrow_after.top.rgba32()],
        "below": [style.arrow_before.bottom.rgba32(), style.arrow_after.bottom.rgba32()],
        "menu": surface(tooltip),
        "selected": surface(completion_selection_colors_in_root(root, state, false)),
        "disabled": surface(completion_selection_colors_in_root(root, state, true)),
    })
}

fn browser_value(value: &Value) -> Value {
    if let Some(array) = value.as_array() {
        return Value::Array(array.iter().map(browser_value).collect());
    }
    let Some((_, components)) = value.as_str().unwrap().split_once('(') else {
        return value.clone(); // Stroke width, not a color.
    };
    let mut parts = components.strip_suffix(')').unwrap().split(", ");
    let rgb = (0..3).fold(0, |rgb, _| {
        (rgb << 8) | parts.next().unwrap().parse::<u32>().unwrap()
    });
    let alpha = parts
        .next()
        .map_or(255, |v| (v.parse::<f64>().unwrap() * 255.).round() as u32);
    json!((rgb << 8) | alpha)
}

#[test]
fn stock_view_ties_follow_peer_mount_and_survive_close() {
    let mut rows = include_str!("fixtures/one_dark_view_root_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let mut differences = Vec::new();
    for theme_first in [true, false] {
        let mut check = |step, actual: &[(&str, Value)]| {
            let row = rows.next().unwrap();
            assert_eq!(row["themeFirst"], theme_first);
            assert_eq!(row["step"], step);
            for (editor, paint) in actual {
                let browser = row[editor].as_object().unwrap();
                assert_eq!(paint.as_object().unwrap().len(), browser.len());
                for (key, value) in browser {
                    if paint[key] != browser_value(value) {
                        differences.push(format!(
                            "{theme_first}/{step}/{editor}/{key}: native {}, Chrome {value}",
                            paint[key]
                        ));
                    }
                }
            }
        };
        let mut root = HighlightPaintRoot::default();
        let a = open(&mut root, theme_first);
        check("open", &[("a", paint(&root, &a))]);
        let b = open(&mut root, !theme_first);
        check("join", &[("a", paint(&root, &a)), ("b", paint(&root, &b))]);
        drop(b);
        check("close", &[("a", paint(&root, &a))]);
    }
    assert!(rows.next().is_none());
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
