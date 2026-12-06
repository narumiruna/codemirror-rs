use codemirror_languages::language::{
    angular::angular_utf16_extension,
    css::css_language,
    html::html_language,
    javascript::{JavascriptOptions, javascript_language},
    vue::vue_utf16_extension,
};
use codemirror_state::{
    LanguageData,
    utf16::{EditorSelection, EditorState, Extension, TextInput},
};
use serde_json::Value;

#[test]
fn pinned_stock_template_metadata_uses_exact_numeric_selectors() {
    let probe = |value| LanguageData::default().with("trace", value);
    let mut count = 0;
    for line in include_str!("fixtures/template_numeric_side.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let language = row["language"].as_str().unwrap();
        let name = row["name"].as_str().unwrap();
        let template = match language {
            "angular" => angular_utf16_extension(),
            "vue" => vue_utf16_extension(),
            _ => panic!("unknown template language {language}"),
        };
        let extensions = Extension::group([
            template,
            html_language().utf16_data(probe('H')),
            css_language().utf16_data(probe('C')),
            javascript_language(JavascriptOptions::default()).utf16_data(probe('J')),
        ]);
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            extensions,
        )
        .unwrap_or_else(|error| panic!("{language}/{name}: {error:?}"));
        let sides: Vec<f64> = row["sides"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().parse().unwrap())
            .collect();
        let mut samples = row["samples"].as_array().unwrap().iter().peekable();
        let mut expected = "";
        for at in 0..=units.len() + 1 {
            if samples.peek().is_some_and(|sample| sample[0] == at) {
                expected = samples.next().unwrap()[1].as_str().unwrap();
                assert_eq!(expected.len(), sides.len());
            }
            for (&side, want) in sides.iter().zip(expected.chars()) {
                let actual = state
                    .language_data_at_with_side::<char>("trace", at, side)
                    .unwrap();
                let expected = if want == '-' {
                    &[][..]
                } else {
                    std::slice::from_ref(&want)
                };
                assert_eq!(actual, expected, "{language}/{name}: unit {at} side {side}");
                count += 1;
            }
        }
        assert!(samples.next().is_none());
    }
    assert_eq!(count, 140_907);
}
