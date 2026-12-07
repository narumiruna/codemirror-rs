use std::sync::{Arc, Mutex};

use codemirror_state::{self as byte, Assoc, utf16 as unit};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/state_query_edges.json")).unwrap()
}

#[test]
fn mapping_a_selection_only_visits_endpoints_for_nonempty_descriptions() {
    for row in fixture()["mappings"].as_array().unwrap() {
        let set = unit::ChangeSet::from_json(&row[0].to_string()).unwrap();
        let unit = unit::EditorSelection::single(3, 1)
            .map(&set, Assoc::Before)
            .ok();
        let desc =
            byte::ChangeDesc::from_json(&serde_json::from_str(&set.desc().to_json()).unwrap())
                .unwrap();
        let byte = byte::EditorSelection::single(3, 1).map_desc(&desc).ok();
        assert_eq!(
            json!(unit.map(|s| serde_json::from_str::<Value>(&s.to_json()).unwrap())),
            row[1]
        );
        assert_eq!(json!(byte.map(|s| s.to_json())), row[1]);
    }
}

#[test]
fn categorizer_reads_scalar_word_chars_at_the_original_position() {
    let expected = fixture();
    for representation in 0..3 {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let data = unit::language_data_provider_with_side({
            let calls = calls.clone();
            move |_, at, side| {
                calls.lock().unwrap().push(json!([at, side as i32]));
                let text = if at == 2 { "" } else { "😀-" };
                let data = unit::LanguageData::default();
                vec![
                    Arc::new(match representation {
                        0 => data.with("wordChars", text),
                        1 => data.with("wordChars", text.to_owned()),
                        _ => data.with("wordChars", Arc::<str>::from(text)),
                    }),
                    Arc::new(unit::LanguageData::default().with("wordChars", ".")),
                ]
            }
        });
        let state = unit::EditorState::new_with_extensions(
            unit::TextInput::Units(&[97]),
            unit::EditorSelection::single(0, 0),
            data,
        )
        .unwrap();
        let classes = [0, 2, 3].map(|at| {
            let cat = state.char_categorizer(at);
            [45, 46, 0xd83d, 0xde00, 32].map(|u| cat.category(&[u]) as u8)
        });
        assert_eq!(json!(classes), expected["classes"]);
        assert_eq!(json!(*calls.lock().unwrap()), expected["calls"]);
    }
}
