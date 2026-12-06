use codemirror_languages::language::{
    css::css_language,
    html::html_language,
    javascript::{JavascriptOptions, javascript_language},
};
use codemirror_state::{
    LanguageData,
    utf16::{EditorSelection, EditorState, Extension, TextInput},
};
use serde_json::Value;

#[test]
fn unsupported_numeric_sides_stay_in_the_direct_html_root() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/html_numeric_side.json")).unwrap();
    let units: Vec<_> = fixture["doc"].as_str().unwrap().encode_utf16().collect();
    let html = html_language().with_stock_mounts();
    let probe = |marker| LanguageData::default().with("probe", marker);
    let state = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        Extension::group([
            html.utf16_extension(),
            html.utf16_data(probe('H')),
            css_language().utf16_data(probe('C')),
            javascript_language(JavascriptOptions::default()).utf16_data(probe('J')),
        ]),
    )
    .unwrap();
    let at = |position, side| {
        state
            .language_data_at_with_side::<char>("probe", position, side)
            .unwrap()
    };

    // Check inside a body, a quoted overlay, and an unquoted overlay.
    let controls: Vec<(usize, char)> = serde_json::from_value(fixture["controls"].clone()).unwrap();
    for (position, marker) in controls {
        for side in [-1.0, -0.0, 1.0] {
            assert_eq!(at(position, side), [marker]);
        }
    }
    let root: char = serde_json::from_value(fixture["root"].clone()).unwrap();
    for side in fixture["unsupported"].as_array().unwrap() {
        let side: f64 = side.as_str().unwrap().parse().unwrap();
        for position in 0..=units.len() + 1 {
            assert_eq!(
                at(position, side),
                [root],
                "side {side}, position {position}"
            );
        }
    }
}
