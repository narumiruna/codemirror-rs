use codemirror_languages::language::{
    angular::angular_utf16_extension, css::css_language, html::html_language,
    javascript::javascript_language,
};
use codemirror_state::{
    LanguageData,
    utf16::{EditorSelection, EditorState, Extension, Text, TextInput},
};
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/angular_numeric_routing.jsonl");

fn state(text: &Text) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(0, 0),
        Extension::group([
            angular_utf16_extension(),
            html_language().utf16_data(LanguageData::default().with("trace", 'H')),
            css_language().utf16_data(LanguageData::default().with("trace", 'C')),
            javascript_language(Default::default())
                .utf16_data(LanguageData::default().with("trace", 'J')),
        ]),
    )
    .unwrap()
}

fn trace(state: &EditorState, at: usize, side: f64) -> char {
    match state
        .language_data_at_with_side::<char>("trace", at, side)
        .unwrap()
        .as_slice()
    {
        [] => '-',
        [hit] => *hit,
        rows => panic!("unexpected metadata rows at {at}, side {side}: {rows:?}"),
    }
}

#[test]
fn overwritten_overlays_keep_their_first_promotion_but_not_their_boundary() {
    for line in FIXTURE.lines().take(2) {
        let proof: Value = serde_json::from_str(line).unwrap();
        let doc = proof["doc"].as_str().unwrap();
        let units: Vec<_> = doc.encode_utf16().collect();
        let state = state(&Text::from_lines(&[&units]).unwrap());
        for key in ["boundary", "promotion"] {
            let (at, side, want, alternative): (usize, f64, char, char) =
                serde_json::from_value(proof[key].clone()).unwrap();
            assert_ne!(want, alternative);
            assert_eq!(trace(&state, at, side), want, "{doc} at {at}, side {side}");
        }
    }
}

#[test]
fn stock_angular_numeric_metadata_uses_mounted_topology() {
    let mut mismatches = Vec::new();
    let mut count = 0;
    for line in FIXTURE.lines().skip(2) {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let sides: Vec<String> = serde_json::from_value(row["sides"].clone()).unwrap();
        let samples: Vec<(usize, String)> = serde_json::from_value(row["samples"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = state(&text);
        let sides = sides
            .iter()
            .map(|side| side.parse::<f64>().unwrap())
            .collect::<Vec<_>>();
        let end = text.len() + 3;
        assert_eq!(samples[0].0, 0);
        for (i, (start, expected)) in samples.iter().enumerate() {
            let stop = samples.get(i + 1).map_or(end, |next| next.0);
            assert!(*start < stop && stop <= end);
            assert_eq!(expected.len(), sides.len());
            for at in *start..stop {
                for (&side, expected) in sides.iter().zip(expected.chars()) {
                    let got = trace(&state, at, side);
                    if got != expected {
                        count += 1;
                        if mismatches.len() < 8 {
                            mismatches.push(format!(
                                "{name}: {at}, side {side}: want {expected}, got {got}"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert_eq!(count, 0, "{}", mismatches.join("\n"));
}
