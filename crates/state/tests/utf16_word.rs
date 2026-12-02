use std::sync::Arc;

use codemirror_state::{
    CharCategory,
    utf16::{EditorSelection, EditorState, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn category(category: CharCategory) -> u8 {
    match category {
        CharCategory::Word => 0,
        CharCategory::Space => 1,
        CharCategory::Other => 2,
    }
}

#[test]
fn unit_word_queries_match_pinned_categories_and_ranges() {
    for line in include_str!("fixtures/utf16_word.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let document = row["doc"].as_str().unwrap();
        let doc = Text::from_json(document).unwrap();
        let probes: Vec<Vec<u16>> = serde_json::from_value(row["probes"].clone()).unwrap();
        let providers: Vec<(usize, usize, Vec<u16>)> =
            serde_json::from_value(row["providers"].clone()).unwrap();
        let mut config = StateConfig::default();
        for (from, to, characters) in providers {
            let characters: Arc<[u16]> = characters.into();
            config = config.with_word_characters(move |_, at| {
                (from..to).contains(&at).then(|| characters.clone())
            });
        }
        let state = EditorState::new_with_config(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            config,
        )
        .unwrap();
        for (at, expected) in row["queries"].as_array().unwrap().iter().enumerate() {
            let cat = state.char_categorizer(at);
            let categories: Vec<_> = probes
                .iter()
                .map(|units| category(cat.category(units)))
                .collect();
            assert_eq!(
                json!(categories),
                expected[1],
                "{document} at {at}: categories"
            );
            let word = state
                .word_range_at(at)
                .map(|range| [range.start, range.end]);
            assert_eq!(json!(word), expected[0], "{document} at {at}: word");
        }
        assert_eq!(state.word_range_at(doc.len() + 1), None);
    }
}
