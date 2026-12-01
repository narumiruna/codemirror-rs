//! Frozen `StringStream.match` results from `@codemirror/streamparser` 6.0.0
//! in Chromium. The Rust test does not run JavaScript.

use std::num::NonZeroUsize;

use codemirror_rs::stream_parser::utf16::{RegExp, RegExpError, RegExpMatch, StringStream};
use serde_json::{Value, json};

fn text(units: &[u16]) -> String {
    String::from_utf16(units).unwrap()
}

#[test]
fn legacy_class_identity_escapes_fold_within_ascii() {
    for row in include_str!("fixtures/stream_parser_legacy_class_identity_escapes.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let regex = RegExp::new(
            case["source"].as_str().unwrap(),
            case["flags"].as_str().unwrap(),
        );
        if case["invalid"] == true {
            assert!(matches!(regex, Err(RegExpError::Pattern(_))), "{row}");
            continue;
        }
        let mut regex = regex.unwrap_or_else(|error| panic!("{row}: {error}"));
        regex.last_index = case["lastIndex"].as_i64().unwrap() as isize;
        let line: Vec<u16> = case["text"].as_str().unwrap().encode_utf16().collect();
        let mut stream = StringStream::new(&line, NonZeroUsize::new(4).unwrap(), 2);
        stream.pos = case["pos"].as_i64().unwrap() as isize;
        stream.start_token();
        let result = match stream.match_regex(&mut regex, case["consume"].as_bool().unwrap()) {
            None => Value::Null,
            Some(RegExpMatch::Global(matches)) => {
                json!(matches.into_iter().map(text).collect::<Vec<_>>())
            }
            Some(RegExpMatch::Single(matched)) => json!({
                "captures": matched.captures().map(|value| value.map(text)).collect::<Vec<_>>(),
                "indices": matched.indices().unwrap().map(|range| range.map(|r| [r.start, r.end])).collect::<Vec<_>>(),
            }),
        };
        assert_eq!(result, case["result"], "{row}");
        assert_eq!(json!(stream.pos), case["end"], "{row}");
        assert_eq!(json!(regex.last_index), case["lastAfter"], "{row}");
        assert_eq!(json!(text(stream.current())), case["current"], "{row}");
    }
}
