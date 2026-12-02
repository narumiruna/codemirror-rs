use std::sync::{Arc, Mutex};

use codemirror_rs::utf16::{
    EditorSelection, EditorState, StateConfig, Text, TextInput,
    search::{LiteralQueryOptions, StateSearchCursor},
};
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn unit_literal_filtering_matches_pinned_query_candidates() {
    for line in include_str!("fixtures/search_utf16_literal_query.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let wire = case["doc"].as_str().unwrap();
        let doc = Text::from_json(wire).unwrap();
        let extra: Arc<[u16]> = serde_json::from_value::<Vec<u16>>(case["extra"].clone())
            .unwrap()
            .into();
        let config = StateConfig::default().with_word_characters(move |_, at| {
            (at == 1 && !extra.is_empty()).then(|| extra.clone())
        });
        let caret = number(&case["caret"]);
        let state = EditorState::new_with_config(
            TextInput::Text(&doc),
            EditorSelection::single(caret, caret),
            config,
        )
        .unwrap();
        let query: Vec<u16> = serde_json::from_value(case["query"].clone()).unwrap();
        let reject: Option<Vec<usize>> = serde_json::from_value(case["reject"].clone()).unwrap();
        let seen = Mutex::new(Vec::new());
        let test = |units: &[u16], state: &EditorState, range: std::ops::Range<usize>| {
            seen.lock().unwrap().push(json!([
                units,
                range.start,
                range.end,
                state.selection().main().head()
            ]));
            !reject.as_ref().unwrap().contains(&range.start)
        };
        let options = LiteralQueryOptions {
            ignore_case: case["ignoreCase"] == true,
            whole_word: case["wholeWord"] == true,
            test: reject.as_ref().map(|_| &test as &_),
        };
        let mut cursor = StateSearchCursor::new(
            &state,
            &query,
            number(&case["from"])..number(&case["to"]),
            options,
        )
        .unwrap();
        let hits: Vec<_> = cursor
            .by_ref()
            .map(|hit| json!([hit.range.start, hit.range.end, hit.precise]))
            .collect();
        assert_eq!(json!(hits), case["result"], "{wire}: hits");
        assert!(cursor.next().is_none());
        assert_eq!(json!(*seen.lock().unwrap()), case["seen"], "{wire}: tests");
    }
}
