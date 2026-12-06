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
fn strict_stock_html_preserves_topology_for_direct_mounts() {
    check(true);
}

#[test]
fn ordinary_permissive_stock_html_keeps_the_same_mount_topology() {
    check(false);
}

fn check(strict: bool) {
    let language = html_language()
        .with_stock_mounts()
        .configure(None, Some(strict));
    let probe = |value| LanguageData::default().with("trace", value);
    let extensions = Extension::group([
        language.utf16_extension(),
        language.utf16_data(probe('H')),
        css_language().utf16_data(probe('C')),
        javascript_language(JavascriptOptions::default()).utf16_data(probe('J')),
    ]);
    let mut queries = 0;
    for line in include_str!("fixtures/html_multi_mount_numeric.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let units: Vec<u16> = serde_json::from_value(row["units"].clone()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            extensions.clone(),
        )
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let sides: Vec<f64> = row["sides"]
            .as_array()
            .unwrap()
            .iter()
            .map(|side| side.as_str().unwrap().parse().unwrap())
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
                assert_eq!(actual, [want], "{name}: unit {at} side {side}");
                queries += 1;
            }
        }
        assert!(samples.next().is_none());
    }
    assert_eq!(queries, 85_400);
}
