use std::collections::HashMap;

use codemirror_rs::{
    Compartment, EditorState, Extension, Precedence, Transaction,
    theme_one_dark::{
        Color, Stroke,
        ViewColorProperty::{Background, BorderBottom, BorderTop},
        ViewColorRole::{Tooltip, TooltipArrowAfter, TooltipArrowBefore},
        dark_appearance, one_dark_theme, override_view_color, tooltip_style,
        tooltip_surface_colors,
    },
};
use serde_json::Value;

fn color(hex: &Value) -> Color {
    Color::from_rgba32(u32::from_str_radix(hex.as_str().unwrap(), 16).unwrap())
}

#[test]
fn tooltip_frame_matches_pinned_light_dark_and_placed_arrow_layers() {
    let mut rows = include_str!("fixtures/one_dark_tooltip_frame_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let palette = &header["palette"];
    let layers = HashMap::from([
        ("theme", one_dark_theme()),
        ("dark", dark_appearance()),
        (
            "fill",
            override_view_color(Tooltip, Background, color(&palette["fill"])),
        ),
        (
            "edge",
            override_view_color(TooltipArrowBefore, BorderTop, color(&palette["edge"])),
        ),
        (
            "inner",
            override_view_color(TooltipArrowAfter, BorderBottom, color(&palette["inner"])),
        ),
        (
            "clear",
            override_view_color(TooltipArrowBefore, BorderBottom, color(&palette["clear"])),
        ),
    ]);
    let slot = Compartment::new();
    let mut state =
        EditorState::with_extensions("above\nbelow", slot.of(Extension::default())).unwrap();
    let original = state.clone();
    for row in rows {
        let layers = row["applied"].as_array().unwrap().iter().map(|label| {
            let label = label.as_str().unwrap();
            let (name, precedence) = match label.split_once(':') {
                Some((name, "high")) => (name, Precedence::High),
                Some((name, "low")) => (name, Precedence::Low),
                None => (label, Precedence::Default),
                _ => panic!("unexpected precedence: {label}"),
            };
            layers[name].clone().with_precedence(precedence)
        });
        state
            .update(
                Transaction::default().with_effects([slot.reconfigure(Extension::group(layers))]),
            )
            .unwrap();
        assert_eq!(state.text(), original.text());
        assert_eq!(state.selection(), original.selection());
        let name = row["name"].as_str().unwrap();
        let style = tooltip_style(&state);
        assert_eq!(
            style.background,
            tooltip_surface_colors(&state, color(&palette["edge"])).background,
            "{name}: same body fill"
        );
        for (side, arrow) in [
            ("above", [style.arrow_before.top, style.arrow_after.top]),
            (
                "below",
                [style.arrow_before.bottom, style.arrow_after.bottom],
            ),
        ] {
            let expected = &row[side];
            let border = expected["border"].as_array().map(|border| Stroke {
                width_px: u8::try_from(border[0].as_u64().unwrap()).unwrap(),
                color: color(&border[1]),
            });
            assert_eq!(
                style.background,
                color(&expected["fill"]),
                "{name}: {side} fill"
            );
            assert_eq!(style.border, border, "{name}: {side} border");
            assert_eq!(
                arrow,
                [color(&expected["arrow"][0]), color(&expected["arrow"][1])],
                "{name}: {side} arrow"
            );
        }
    }
    assert_eq!(tooltip_style(&original), tooltip_style(&state));
}
