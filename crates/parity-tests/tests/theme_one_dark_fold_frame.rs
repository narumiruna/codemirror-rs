use codemirror_rs::{
    Compartment, EditorState, Extension, Precedence, Transaction,
    language::fold::{code_folding, fold_effect, fold_placeholder},
    theme_one_dark::{
        Color,
        ViewColorProperty::{
            Background, BorderBottom, BorderLeft, BorderRight, BorderTop, Foreground,
        },
        ViewColorRole::FoldPlaceholder,
        dark_appearance, fold_placeholder_frame, one_dark_theme, override_view_color,
    },
};
use serde_json::{Value, json};

#[test]
fn fold_widget_frame_matches_independent_edges_and_stock_inline_metrics() {
    let color = |value| Color::from_rgba32(value);
    let layer =
        |properties: &[_]| {
            Extension::group(properties.iter().map(|&(property, value)| {
                override_view_color(FoldPlaceholder, property, color(value))
            }))
        };
    let a = layer(&[
        (Foreground, 0x1020_30ff),
        (Background, 0x4060_8040),
        (BorderTop, 0xaa10_20ff),
        (BorderLeft, 0x3040_50ff),
    ]);
    let b = layer(&[
        (BorderRight, 0x0480_a0ff),
        (BorderBottom, 0x9070_5080),
        (BorderTop, 0x0000_0000),
    ]);
    let appearance = Compartment::new();
    let source = "x{\n  🦀\n}end";
    let range = 2..source.find('}').unwrap();
    let mut state = EditorState::with_extensions(
        source,
        Extension::group([code_folding(), appearance.of(Extension::default())]),
    )
    .unwrap();
    state
        .update(Transaction::default().with_effects([fold_effect().of(range.clone())]))
        .unwrap();
    for line in include_str!("fixtures/one_dark_fold_frame_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let extensions =
            row["layers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|name| match name.as_str().unwrap() {
                    "dark" => dark_appearance(),
                    "stock" => one_dark_theme(),
                    "a" => a.clone(),
                    "b" => b.clone(),
                    "high-b" => b.clone().with_precedence(Precedence::High),
                    other => panic!("unexpected extension {other}"),
                });
        state
            .update(
                Transaction::default()
                    .with_effects([appearance.reconfigure(Extension::group(extensions))]),
            )
            .unwrap();
        let got = fold_placeholder_frame(&state);
        let hex = |color: Color| format!("{:08x}", color.rgba32());
        assert_eq!(row["foreground"], hex(got.surface.foreground), "{line}");
        assert_eq!(row["background"], hex(got.surface.background), "{line}");
        let edges = got
            .edges
            .map(|edge| edge.map(|stroke| json!([stroke.width_px, hex(stroke.color)])));
        assert_eq!(row["edges"], json!(edges), "{line}");
        let margin = [got.inline_margin_px; 2];
        let padding = [got.inline_padding_px; 2];
        assert_eq!(row["margin"], json!(margin), "{line}");
        assert_eq!(row["padding"], json!(padding), "{line}");
        assert!(
            (row["radius"].as_f64().unwrap() - f64::from(got.corner_radius_em)).abs() < 0.001,
            "{line}"
        );
        assert_eq!(fold_placeholder(&state, &range).unwrap().text.as_ref(), "…");
        assert_eq!(state.text().as_str(), source);
    }
}
