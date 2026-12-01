use codemirror_rs::{
    Compartment, EditorState, Extension, Precedence, Transaction,
    theme_one_dark::{
        Color, Stroke,
        ViewColorProperty::{BorderRight, BorderTop},
        ViewColorRole::Tooltip,
        dark_appearance, one_dark_theme, override_view_color, tooltip_frame, tooltip_style,
    },
};
use serde_json::Value;

fn color(hex: u32) -> Color {
    Color::from_rgba32(hex)
}

#[test]
fn physical_tooltip_edges_follow_their_own_color_and_stock_width() {
    let recolor = Extension::group([
        override_view_color(Tooltip, BorderTop, color(0x8b54_2eff)),
        override_view_color(Tooltip, BorderRight, color(0x1040_8080)),
    ])
    .with_precedence(Precedence::High);
    let competing = override_view_color(Tooltip, BorderTop, color(0xffff_ffff));
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions("x", slot.of(Extension::default())).unwrap();
    let original = state.clone();
    let arrows = tooltip_style(&original);
    for line in include_str!("fixtures/one_dark_tooltip_edges.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let extensions = match name {
            "light" | "remove override" => Extension::default(),
            "recolor" => Extension::group([competing.clone(), recolor.clone()]),
            "dark" => Extension::group([dark_appearance(), recolor.clone()]),
            "one dark" => Extension::group([one_dark_theme(), recolor.clone()]),
            "light again" => recolor.clone(),
            _ => panic!("unexpected frame mode: {name}"),
        };
        state
            .update(Transaction::default().with_effects([slot.reconfigure(extensions)]))
            .unwrap();
        let frame = tooltip_frame(&state);
        for (edge, pinned) in [frame.top, frame.right, frame.bottom, frame.left]
            .into_iter()
            .zip(row["edges"].as_array().unwrap())
        {
            let expected = pinned.as_array().map(|pair| Stroke {
                width_px: u8::try_from(pair[0].as_u64().unwrap()).unwrap(),
                color: color(u32::from_str_radix(pair[1].as_str().unwrap(), 16).unwrap()),
            });
            assert_eq!(edge, expected, "{name}");
        }
        if matches!(name, "recolor" | "light again") {
            let style = tooltip_style(&state);
            assert_eq!(style.arrow_before, arrows.arrow_before);
            assert_eq!(style.arrow_after, arrows.arrow_after);
        }
    }
    assert_eq!(tooltip_frame(&original), tooltip_frame(&state));
}
