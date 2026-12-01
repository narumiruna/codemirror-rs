//! Frozen `StringStream.match` results from `@codemirror/streamparser` 6.0.0
//! in Chromium. This test does not run JavaScript.

use std::num::NonZeroUsize;

use codemirror_rs::stream_parser::utf16::{RegExp, RegExpError, RegExpMatch, StringStream};
use serde_json::{Value, json};

#[test]
fn v_class_range_endpoints_use_backspace_not_letter_b() {
    for row in include_str!("fixtures/stream_parser_v_backspace_ranges.jsonl").lines() {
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
            Some(RegExpMatch::Single(matched)) => json!({
                "captures": matched.captures().collect::<Vec<_>>(),
                "indices": matched.indices().unwrap().map(|range| range.map(|r| [r.start, r.end])).collect::<Vec<_>>(),
            }),
            Some(RegExpMatch::Global(_)) => panic!("unexpected global match: {row}"),
        };
        assert_eq!(result, case["result"], "{row}");
        assert_eq!(json!(stream.pos), case["end"], "{row}");
        assert_eq!(json!(regex.last_index), case["lastAfter"], "{row}");
        assert_eq!(json!(stream.current()), case["current"], "{row}");
    }
}
