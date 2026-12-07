use codemirror_state::utf16::{
    LanguageData, language_data_provider_number,
    numeric::{EditorSelection, EditorState, Error, Text},
};
use serde_json::Value;
use std::sync::{Arc, Mutex};
#[test]
fn word_at_keeps_number_coordinates_for_callbacks_and_ranges() {
    for row in include_str!("fixtures/number_word.jsonl").lines() {
        let r: Value = serde_json::from_str(row).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let extension = language_data_provider_number({
            let events = events.clone();
            move |_, pos, side| {
                events.lock().unwrap().push((pos, side));
                vec![Arc::new(LanguageData::default().with("wordChars", "-"))]
            }
        });
        let state = EditorState::with_extensions(
            Text::from_json(r#"["ab-c","q😀é !!"]"#).unwrap(),
            EditorSelection::single(0.25, 0.25),
            extension,
        )
        .unwrap();
        match state.word_at(r["p"].as_f64().unwrap()) {
            Ok(Some(range)) => {
                assert_eq!(Some(range.anchor()), r["result"][0].as_f64(), "{row}");
                assert_eq!(Some(range.head()), r["result"][1].as_f64(), "{row}");
            }
            Ok(None) => assert!(r["result"].is_null(), "{row}"),
            Err(Error::RangeError) => assert_eq!(r["result"], "RangeError"),
            Err(Error::TypeError) => assert_eq!(r["result"], "TypeError"),
            Err(e) => panic!("{row}: {e:?}"),
        }
        assert_eq!(
            *events.lock().unwrap(),
            serde_json::from_value::<Vec<(f64, f64)>>(r["events"].clone()).unwrap(),
            "{row}"
        );
    }
}
