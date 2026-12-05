use codemirror_rs::{
    Compartment, EditorSelection, EditorState, Extension, Transaction,
    language::{
        HighlightLayer::{Active, Fallback},
        HighlightProperties, HighlightRule, HighlightSelector as Tag, HighlightStyle, HighlightTag,
        HighlightTheme, static_highlight_style,
    },
    theme_one_dark::{
        Color, EditorSurfaceColors, dark_appearance, dark_appearance_enabled,
        editor_surface_colors, highlight_configuration, highlight_layer, highlighting_for,
        highlighting_for_language, one_dark_highlighting, one_dark_theme, override_editor_surface,
        view_style,
    },
};
use serde_json::Value;

const DARK: HighlightStyle<'static> = static_highlight_style!(&[HighlightRule::new(
    &[Tag::new("keyword")],
    HighlightProperties::color(Color::from_rgba32(0x80a0_ffff)),
)])
.with_theme(HighlightTheme::Dark);
const LIGHT: HighlightStyle<'static> = static_highlight_style!(&[HighlightRule::new(
    &[Tag::new("keyword")],
    HighlightProperties::color(Color::from_rgba32(0x363e_70ff)),
)])
.with_theme(HighlightTheme::Light);
const FALLBACK: HighlightStyle<'static> = static_highlight_style!(&[
    HighlightRule::new(
        &[Tag::new("keyword")],
        HighlightProperties::color(Color::from_rgba32(0x1155_33ff)),
    ),
    HighlightRule::new(
        &[Tag::new("punctuation")],
        HighlightProperties::color(Color::from_rgba32(0x3366_55ff)),
    ),
]);

fn color(hex: Option<&str>) -> Option<Color> {
    hex.map(|hex| Color::from_rgba32(u32::from_str_radix(hex, 16).unwrap()))
}

#[test]
fn custom_dark_view_keeps_appearance_separate_from_stock_paint_and_syntax() {
    let surface = override_editor_surface(EditorSurfaceColors {
        foreground: Some(Color::from_rgba32(0xa1b2_c3ff)),
        background: Some(Color::from_rgba32(0x1425_36ff)),
    });
    let dark_host = Extension::group([surface.clone(), dark_appearance()]);
    let slots = ["syntax", "host", "appearance", "stock", "dark", "light"]
        .map(|name| (name, Compartment::new()));
    let source = "one dark";
    let selection = EditorSelection::single(1, 4);
    let mut state = EditorState::with_extensions(
        source,
        Extension::group(
            [highlight_layer(Fallback(FALLBACK))]
                .into_iter()
                .chain(slots.iter().map(|(_, slot)| slot.of(Extension::default()))),
        ),
    )
    .unwrap();
    state
        .update(Transaction::default().with_selection(selection.clone()))
        .unwrap();

    for line in include_str!("fixtures/one_dark_appearance_browser.jsonl").lines() {
        let step: Value = serde_json::from_str(line).unwrap();
        let name = step["name"].as_str().unwrap();
        let effects = step["changes"].as_array().unwrap().iter().map(|change| {
            let slot = change[0].as_str().unwrap();
            let extension = match change[1].as_str().unwrap() {
                "empty" => Extension::default(),
                "lightHost" => surface.clone(),
                "darkHost" => dark_host.clone(),
                "darkFlag" => dark_appearance(),
                "stock" => one_dark_theme(),
                "syntax" => one_dark_highlighting(),
                "darkSyntax" => highlight_layer(Active(DARK)),
                "lightSyntax" => highlight_layer(Active(LIGHT)),
                other => panic!("unknown extension: {other}"),
            };
            slots
                .iter()
                .find(|(key, _)| *key == slot)
                .unwrap()
                .1
                .reconfigure(extension)
        });
        state
            .update(Transaction::default().with_effects(effects))
            .unwrap();
        assert_eq!(state.text().as_str(), source, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        let dark = step["dark"].as_bool().unwrap();
        assert_eq!(dark_appearance_enabled(&state), dark, "{name}");
        assert_eq!(
            view_style(&state).map(|style| style.panels.background),
            color(step["stockPanel"].as_str()),
            "{name}: stock panel"
        );
        assert_eq!(
            editor_surface_colors(&state).background,
            color(step["background"].as_str()),
            "{name}: editor background"
        );
        let appearance = if dark {
            HighlightTheme::Dark
        } else {
            HighlightTheme::Light
        };
        assert_eq!(highlight_configuration(&state).1, appearance, "{name}");
        for tag in ["keyword", "punctuation"] {
            let tags = [HighlightTag::new(tag)];
            let expected = color(step[tag].as_str())
                .map_or(HighlightProperties::EMPTY, HighlightProperties::color);
            assert_eq!(
                highlighting_for(&state, &tags, None),
                expected,
                "{name}: {tag}"
            );
            assert_eq!(
                highlighting_for_language(&state, &tags, None),
                expected,
                "{name}: language query for {tag}"
            );
        }
    }
}
