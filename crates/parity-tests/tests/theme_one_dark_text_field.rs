use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Precedence, Transaction,
    theme_one_dark::{
        Color, SurfaceStyle,
        ViewColorProperty::{Background, Foreground},
        ViewColorRole::Panel,
        dark_appearance, one_dark, one_dark_highlighting, one_dark_theme, override_view_color,
        panel_style, text_field_style,
    },
    view::panels::PanelPlacement,
};
use serde_json::{Value, json};

fn color(rgba: u32) -> Color {
    Color::from_rgba32(rgba)
}

fn hex(color: Color) -> String {
    format!("{:08x}", color.rgba32())
}

fn surface(foreground: Color, background: Color) -> Value {
    json!({"foreground": hex(foreground), "background": hex(background)})
}

#[test]
fn stock_text_fields_match_pinned_chromium_during_theme_reconfiguration() {
    let slot = Compartment::new();
    let mut state =
        EditorState::with_extensions("needle\nnext", slot.of(Extension::default())).unwrap();
    let selection = EditorSelection::single(0, 6);
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();
    let panel = Extension::group([
        override_view_color(Panel, Foreground, color(0x8e40_1cff)),
        override_view_color(Panel, Background, color(0xdbea_ffff)),
    ])
    .with_precedence(Precedence::High);

    for line in include_str!("fixtures/one_dark_text_field_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let step = row["step"].as_str().unwrap();
        let extensions = match step {
            "light" | "removed" => Extension::default(),
            "highlight only" => one_dark_highlighting(),
            "dark" => dark_appearance(),
            "theme" => one_dark_theme(),
            "combined" => one_dark(),
            "panel override" | "themed parents" => Extension::group([one_dark(), panel.clone()]),
            "dark parents" => Extension::group([dark_appearance(), panel.clone()]),
            "light parents" => panel.clone(),
            _ => panic!("unexpected text field mode: {step}"),
        };
        state
            .update(Transaction::default().with_effects([slot.reconfigure(extensions)]))
            .unwrap();
        assert_eq!(state.text().as_str(), "needle\nnext");
        assert_eq!(state.selection(), &selection);

        let fields = row["fields"].as_array().unwrap();
        assert_eq!(fields.len(), 3);
        for (field, (name, placement, side)) in fields.iter().zip([
            ("Find", PanelPlacement::Top, "top"),
            ("Replace", PanelPlacement::Top, "top"),
            ("Go to line", PanelPlacement::Bottom, "bottom"),
        ]) {
            let group = panel_style(&state, placement);
            let (foreground, background) = if step.ends_with("parents") {
                match placement {
                    PanelPlacement::Top => (color(0xab68_24ff), color(0x2448_6c80)),
                    PanelPlacement::Bottom => (color(0x1564_49ff), color(0x8541_42ff)),
                }
            } else {
                (group.foreground, color(0))
            };
            assert_eq!(field["placement"], side, "{step}: {name}");
            assert_eq!(
                field["parent"],
                surface(foreground, background),
                "{step}: {name}"
            );
            let paint = text_field_style(
                &state,
                SurfaceStyle {
                    foreground,
                    background,
                },
            );
            assert_eq!(
                field["paint"],
                surface(paint.foreground, paint.background),
                "{step}: {name}"
            );
            let border = paint.border.unwrap();
            let edges = field["stroke"].as_array().unwrap();
            assert_eq!(edges.len(), 4);
            for edge in edges {
                assert_eq!(
                    *edge,
                    json!(["solid", format!("{}px", border.width_px), hex(border.color)]),
                    "{step}: {name}"
                );
            }
        }
    }
}
