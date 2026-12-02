use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Compartment, EditorSelection, EditorState, Extension, Precedence,
    SelectionRange, Transaction,
    theme_one_dark::{
        Color, ViewColorProperty::Background, ViewColorRole::ActiveLine, active_line_background,
        dark_appearance, one_dark_highlighting, one_dark_theme, override_view_color,
    },
    view::{ViewHighlight, Viewport},
};
use serde_json::{Value, json};

fn fill(color: u32) -> Extension {
    override_view_color(ActiveLine, Background, Color::from_rgba32(color))
}

#[test]
fn active_line_background_matches_pinned_chromium() {
    let theme = Compartment::new();
    let marks = Compartment::new();
    let doc = "alpha\nbeta\ngamma\ndelta";
    let selection = EditorSelection::new(
        vec![SelectionRange::new(1, 8), SelectionRange::new(19, 19)],
        0,
    )
    .unwrap();
    let mut state = EditorState::with_extensions(
        doc,
        Extension::group([
            ALLOW_MULTIPLE_SELECTIONS.of(true),
            theme.of(Extension::default()),
            marks.of(Extension::default()),
        ]),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();

    for row in include_str!("fixtures/one_dark_active_line_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let layers =
            row["applied"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| match id.as_str().unwrap() {
                    "dark" => dark_appearance(),
                    "theme" => one_dark_theme(),
                    "highlight" => one_dark_highlighting(),
                    "lower" => fill(0x9350_27ff).with_precedence(Precedence::Low),
                    "higher" => fill(0x4062_8480).with_precedence(Precedence::High),
                    "transparent" => fill(0x0000_0000).with_precedence(Precedence::High),
                    other => panic!("unknown layer: {other}"),
                });
        let highlight = ViewHighlight::ActiveLine;
        let installed = if row["enabled"].as_bool().unwrap() {
            highlight.extension()
        } else {
            Extension::default()
        };
        state
            .update(Transaction::default().with_effects([
                theme.reconfigure(Extension::group(layers)),
                marks.reconfigure(installed),
            ]))
            .unwrap();

        // Focus belongs to the host; the paint should not need a focus input.
        let color = format!("{:08x}", active_line_background(&state).rgba32());
        let active: Vec<_> = highlight
            .project(&state, &Viewport::complete(state.text()))
            .unwrap()
            .iter(0)
            .map(|line| json!([line.from, color]))
            .collect();
        assert_eq!(json!(active), row["active"], "{name}");
        assert_eq!(state.text().as_str(), doc, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
    }
}
