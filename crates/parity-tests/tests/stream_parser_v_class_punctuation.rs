//! Offline replay of `StringStream.match` from `@codemirror/streamparser` 6.0.0
//! with Node 26.10.0.

use std::num::NonZeroUsize;

use codemirror_rs::stream_parser::utf16::{RegExp, RegExpError, RegExpMatch, StringStream};
use serde_json::{Value, json};

#[test]
fn v_class_punctuation_uses_literal_pairs_without_admitting_reserved_pairs() {
    let mut differences = Vec::new();
    for row in include_str!("fixtures/stream_parser_v_class_punctuation.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let source: Vec<u16> = serde_json::from_value(case["source"].clone()).unwrap();
        let flags = case["flags"].as_str().unwrap();
        let regex = RegExp::new_utf16(&source, flags);
        let actual = if case["invalid"] == true {
            json!({"invalid": matches!(regex, Err(RegExpError::Pattern(_)))})
        } else if let Ok(mut regex) = regex {
            regex.last_index = case["lastIndex"].as_i64().unwrap() as isize;
            let line: Vec<u16> = serde_json::from_value(case["text"].clone()).unwrap();
            let mut stream = StringStream::new(&line, NonZeroUsize::new(4).unwrap(), 2);
            stream.pos = case["pos"].as_i64().unwrap() as isize;
            stream.start_token();
            let result = match stream.match_regex(&mut regex, case["consume"].as_bool().unwrap()) {
                Some(RegExpMatch::Single(matched)) => json!({
                    "captures": matched.captures().collect::<Vec<_>>(),
                    "indices": matched.indices().unwrap()
                        .map(|range| range.map(|r| [r.start, r.end])).collect::<Vec<_>>(),
                }),
                Some(RegExpMatch::Global(_)) => panic!("unexpected global match: {row}"),
                None => Value::Null,
            };
            json!({"result": result, "end": stream.pos, "lastAfter": regex.last_index, "current": stream.current()})
        } else {
            json!({"error": regex.unwrap_err().to_string()})
        };
        if actual
            .as_object()
            .unwrap()
            .iter()
            .any(|(key, value)| &case[key] != value)
        {
            differences.push(format!(
                "/{}/{flags}: {row}\n got {actual}",
                String::from_utf16_lossy(&source)
            ));
        }
    }
    assert!(
        differences.is_empty(),
        "{} differences:\n{}",
        differences.len(),
        differences.join("\n")
    );
}
