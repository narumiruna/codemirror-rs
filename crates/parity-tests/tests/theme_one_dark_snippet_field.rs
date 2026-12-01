use codemirror_rs::{
    Compartment, EditorState, Extension, Transaction,
    autocomplete::{
        Snippet, active_snippet, clear_snippet, snippet_state_extension, start_snippet,
    },
    theme_one_dark::{
        Color, dark_appearance, one_dark_highlighting, one_dark_theme, snippet_field_background,
    },
};
use serde_json::Value;

#[test]
fn stock_snippet_field_fill_tracks_editor_appearance() {
    let mut rows = include_str!("fixtures/one_dark_snippet_field_browser.jsonl")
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
            "one-dark" | "one-dark-restored" | "cleared" => one_dark_theme(),
            _ => panic!("unexpected case: {name}"),
        };
        state
            .update(Transaction::default().with_effects([slot.reconfigure(theme)]))
            .unwrap();
        if name == "cleared" {
            state.update(clear_snippet(&state).unwrap()).unwrap();
        }
        assert_eq!(
            state.text().as_str(),
            row["doc"].as_str().unwrap(),
            "{name}"
        );
        let selection = state.selection().main();
        assert_eq!(
            selection.anchor() as u64,
            row["anchor"].as_u64().unwrap(),
            "{name}"
        );
        assert_eq!(
            selection.head() as u64,
            row["head"].as_u64().unwrap(),
            "{name}"
        );

        let fill = snippet_field_background(&state);
        let session = active_snippet(&state);
        let fields: Vec<_> = session
            .iter()
            .flat_map(|session| session.fields().iter().flatten())
            .filter(|range| !range.is_empty())
            .map(|range| (range.start as u64, range.end as u64, fill))
            .collect();
        let expected: Vec<_> = row["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|field| {
                let rgba = u32::from_str_radix(field["rgba"].as_str().unwrap(), 16).unwrap();
                (
                    field["from"].as_u64().unwrap(),
                    field["to"].as_u64().unwrap(),
                    Color::from_rgba32(rgba),
                )
            })
            .collect();
        assert_eq!(fields, expected, "{name}: non-empty snippet fields");
    }
}
