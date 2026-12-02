use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, Transaction,
    autocomplete::{
        Snippet, active_snippet, clear_snippet, next_snippet_field, snippet_state_extension,
        start_snippet,
    },
    theme_one_dark::{
        dark_appearance, one_dark_highlighting, one_dark_theme, snippet_field_background,
        snippet_field_position_style,
    },
};
use serde_json::{Value, json};

#[test]
fn empty_snippet_markers_match_pinned_style_and_follow_field_ranges() {
    let fixture = include_str!("fixtures/one_dark_snippet_position_browser.jsonl");
    assert_eq!(fixture.lines().count(), 10);
    let mut rows = fixture
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let setup = rows.next().unwrap();
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        "",
        Extension::group([slot.of(one_dark_theme()), snippet_state_extension()]),
    )
    .unwrap();
    let (insert, session) = Snippet::parse(setup["template"].as_str().unwrap())
        .insert(&state, 0..0, "  ")
        .unwrap();
    state
        .update(insert.with_effects([start_snippet(session.unwrap())]))
        .unwrap();

    for row in rows {
        let name = row["name"].as_str().unwrap();
        let theme = match name {
            "light" => Extension::default(),
            "highlight-only" => one_dark_highlighting(),
            "dark-only" => dark_appearance(),
            "one-dark"
            | "one-dark-large-text"
            | "filled"
            | "emptied"
            | "next-field"
            | "cleared" => one_dark_theme(),
            _ => panic!("unexpected case: {name}"),
        };
        state
            .update(Transaction::default().with_effects([slot.reconfigure(theme)]))
            .unwrap();
        let transaction = match name {
            "filled" => Some(state.replace_selection("é").unwrap()),
            "emptied" => {
                let end = state.selection().main().head();
                let start = end - 'é'.len_utf8();
                Some(Transaction::new(
                    ChangeSet::single(Change::new(start..end, "")).unwrap(),
                ))
            }
            "next-field" => Some(next_snippet_field(&state).unwrap()),
            "cleared" => Some(clear_snippet(&state).unwrap()),
            _ => None,
        };
        if let Some(transaction) = transaction {
            state.update(transaction).unwrap();
        }

        assert_eq!(json!(state.text().as_str()), row["doc"], "{name}");
        let selection = state.selection().main();
        assert_eq!(json!(selection.anchor()), row["anchor"], "{name}");
        assert_eq!(json!(selection.head()), row["head"], "{name}");
        let fill = format!("{:08x}", snippet_field_background(&state).rgba32());
        let mut positions = Vec::new();
        let mut fields = Vec::new();
        if let Some(session) = active_snippet(&state) {
            for range in session.fields().iter().flatten() {
                if range.is_empty() {
                    positions.push(range.start);
                } else {
                    fields.push((range.start, range.end, &fill));
                }
            }
        }
        positions.sort_unstable();
        fields.sort_unstable();
        assert_eq!(json!(fields), row["fields"], "{name}: non-empty fields");
        assert_eq!(
            json!(positions),
            row["positions"],
            "{name}: position markers"
        );
        let expected = &row["style"];
        if positions.is_empty() {
            assert!(expected.is_null(), "{name}");
            continue;
        }
        let style = snippet_field_position_style();
        assert_eq!(
            json!(format!("{:08x}", style.border_color.rgba32())),
            expected["color"],
            "{name}: stroke color"
        );
        let px = |actual: f64, expected: &Value| {
            let expected = expected.as_f64().unwrap();
            assert!(
                (actual - expected).abs() < 0.001,
                "{name}: {actual} != {expected}"
            );
        };
        let font_px = row["fontPx"].as_f64().unwrap();
        px(f64::from(style.border_width_px), &expected["width"]);
        px(f64::from(style.height_em) * font_px, &expected["height"]);
        let side = f64::from(style.horizontal_margin_px);
        let bottom = f64::from(style.bottom_margin_em) * font_px;
        for (index, actual) in [0.0, side, bottom, side].into_iter().enumerate() {
            px(actual, &expected["margins"][index]);
        }
    }
}
