use codemirror_rs::{
    Precedence,
    language::{
        Color, DEFAULT_HIGHLIGHT_STYLE, HighlightContext, HighlightLayer, HighlightPaintRoot,
        HighlightProperties, HighlightRule, HighlightSelector, HighlightStyle, HighlightTag,
        HighlightTheme, LanguageId, json::json_syntax_utf16, static_highlight_style,
    },
    language_data::json_language,
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, Text, TextInput, TransactionSpec,
        theme_one_dark::{
            ONE_DARK_THEME, dark_appearance_enabled, highlight_configuration, highlight_layer,
            highlighting_for_context, mount_highlight_root, one_dark, one_dark_highlighting,
            one_dark_theme, update_highlight_root, view_style,
        },
        view::EditorView,
    },
};
use serde_json::{Value, json};

const SCOPE: LanguageId = LanguageId::new("unit-theme-replay");
const KEYWORD: HighlightSelector = HighlightSelector::new("keyword");
const PUNCTUATION: HighlightSelector = HighlightSelector::new("punctuation");
const DARK: HighlightStyle = static_highlight_style!(&[HighlightRule::new(
    &[KEYWORD, PUNCTUATION],
    HighlightProperties {
        foreground: Some(Color::from_rgba32(0x0080_80ff)),
        italic: true,
        ..HighlightProperties::EMPTY
    },
)])
.with_theme(HighlightTheme::Dark);
const SCOPED: HighlightStyle = static_highlight_style!(&[HighlightRule::new(
    &[KEYWORD],
    HighlightProperties {
        foreground: Some(Color::from_rgba32(0x0099_66ff)),
        bold: true,
        ..HighlightProperties::EMPTY
    },
)])
.with_language_scope(SCOPE);
const PUNCTUATION_ONLY: HighlightStyle = static_highlight_style!(&[HighlightRule::new(
    &[PUNCTUATION],
    HighlightProperties::color(Color::from_rgba32(0x1122_33ff)),
)]);

fn paint(style: HighlightProperties, expected: &Value, name: &str) {
    let color = style
        .foreground
        .map(|color| format!("{:08x}", color.rgba32()));
    assert_eq!(
        color.as_deref(),
        expected["color"].as_str(),
        "{name}: color"
    );
    assert_eq!(style.bold, expected["fontWeight"] == "700", "{name}: bold");
    assert_eq!(
        style.italic,
        expected["fontStyle"] == "italic",
        "{name}: italic"
    );
}

#[test]
fn installed_unit_theme_replays_view_and_highlight_channels_independently() {
    let source = Text::from_json(r#"["\ud800\udc01", "\udc00"]"#).unwrap();
    let selection = EditorSelection::single(1, 1);
    let slots = ["view", "highlight", "extra"].map(|name| (name, Compartment::new()));
    let state = EditorState::new_with_extensions(
        TextInput::Text(&source),
        selection.clone(),
        Extension::group(slots.iter().map(|(_, slot)| slot.of(Extension::default()))),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let oracle: Value =
        serde_json::from_str(include_str!("fixtures/theme_one_dark_reconfigure.json")).unwrap();
    for step in oracle["steps"].as_array().unwrap() {
        let name = step["name"].as_str().unwrap();
        let effects: Vec<_> = step["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|change| {
                let id = change[0].as_str().unwrap();
                let extension = match change[1].as_str().unwrap() {
                    "appendFallback" => {
                        return highlight_layer(HighlightLayer::Fallback(DEFAULT_HIGHLIGHT_STYLE))
                            .append();
                    }
                    "empty" => Extension::default(),
                    "theme" => one_dark_theme(),
                    "highlight" => one_dark_highlighting(),
                    "preset" => one_dark(),
                    "dark" => highlight_layer(HighlightLayer::Active(DARK)),
                    "darkHigh" => highlight_layer(HighlightLayer::Active(DARK))
                        .with_precedence(Precedence::High),
                    "scoped" => highlight_layer(HighlightLayer::Active(SCOPED)),
                    "punctuationFallback" => {
                        highlight_layer(HighlightLayer::Fallback(PUNCTUATION_ONLY))
                    }
                    bad => panic!("unknown layer {bad}"),
                };
                slots
                    .iter()
                    .find(|(name, _)| *name == id)
                    .unwrap()
                    .1
                    .reconfigure(extension)
            })
            .collect();
        view.dispatch(&[TransactionSpec {
            effects: &effects,
            ..TransactionSpec::default()
        }])
        .unwrap();
        let state = view.state();
        assert_eq!(state.text(), &source, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        assert_eq!(
            json!(dark_appearance_enabled(state)),
            step["dark"],
            "{name}"
        );
        assert_eq!(
            view_style(state),
            (step["dark"] == true).then_some(&ONE_DARK_THEME),
            "{name}"
        );
        for (key, tag, context) in [
            ("keyword", "keyword", None),
            ("punctuation", "punctuation", None),
            ("link", "link", None),
            ("inScope", "keyword", Some(HighlightContext::new(SCOPE))),
            (
                "otherScope",
                "keyword",
                Some(HighlightContext::new(LanguageId::new("different-language"))),
            ),
        ] {
            paint(
                highlighting_for_context(state, &[HighlightTag::new(tag)], context),
                &step[key],
                name,
            );
        }
    }
}

#[test]
fn lossless_view_theme_remounts_shared_paint_without_a_text_edit() {
    const CUSTOM: HighlightStyle = static_highlight_style!(&[HighlightRule::new(
        &[KEYWORD],
        HighlightProperties {
            foreground: Some(Color::from_rgba32(0x2468_acff)),
            italic: true,
            ..HighlightProperties::EMPTY
        },
    )]);
    let custom = highlight_layer(HighlightLayer::Active(CUSTOM));
    let stock = one_dark_highlighting();
    let theme = one_dark_theme();
    let mut root = HighlightPaintRoot::default();
    let mut editors = std::collections::BTreeMap::new();
    for line in include_str!("fixtures/one_dark_shared_root_browser.jsonl")
        .lines()
        .skip(25)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["editor"].as_str().unwrap().to_owned();
        let extension = Extension::group(row["layers"].as_array().unwrap().iter().map(|layer| {
            match layer.as_str().unwrap() {
                "custom" => custom.clone(),
                "stock" => stock.clone(),
                "theme" => theme.clone(),
                invalid => panic!("unknown layer {invalid}"),
            }
        }));
        if row["operation"] == "open" {
            let slot = Compartment::new();
            let state = EditorState::new_with_extensions(
                TextInput::Units(&[0xdc00]),
                EditorSelection::single(0, 0),
                slot.of(extension),
            )
            .unwrap();
            mount_highlight_root(&mut root, &state);
            editors.insert(name, (slot, EditorView::new(state)));
        } else {
            let (slot, view) = editors.get_mut(&name).unwrap();
            let report = view
                .dispatch(&[TransactionSpec {
                    effects: &[slot.reconfigure(extension)],
                    ..TransactionSpec::default()
                }])
                .unwrap();
            update_highlight_root(&mut root, report.start_state(), report.state());
        }
        for (name, expected) in row["paint"].as_object().unwrap() {
            let state = editors[name].1.state();
            assert_eq!(state.text().to_units(), [0xdc00]);
            let (layers, theme) = highlight_configuration(state);
            let style =
                root.highlighting_for(&layers, &[HighlightTag::new("keyword")], None, theme);
            let [r, g, b, a] = style.foreground.unwrap().rgba32().to_be_bytes();
            assert_eq!(a, 255);
            assert_eq!(
                json!(format!("rgb({r}, {g}, {b})")),
                expected["color"],
                "{}: {name}",
                row["step"]
            );
            assert_eq!(json!(style.italic), expected["italic"]);
        }
    }
}

#[test]
fn parsed_unit_spans_use_stock_colors_without_replacing_surrogates() {
    for line in include_str!("fixtures/theme_one_dark_utf16_spans.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(10, 10),
            Extension::group([json_language().utf16_extension(), one_dark()]),
        )
        .unwrap();
        let parsed = json_syntax_utf16(&state).unwrap().unwrap();
        let paint: Vec<_> = parsed
            .highlights(0..source.len())
            .unwrap()
            .filter_map(|span| {
                highlighting_for_context(&state, span.tags, None)
                    .foreground
                    .map(|color| {
                        json!([
                            span.range.start,
                            span.range.end,
                            format!("{:08x}", color.rgba32())
                        ])
                    })
            })
            .collect();
        assert_eq!(json!(paint), row["spans"]);
        assert_eq!(state.text().to_units(), source);
    }
}
