//! Replay legacy ignore-case `StringStream.match` results from the pinned npm package.
//! The escaped punctuation fixture uses headless Chromium.

use std::num::NonZeroUsize;

use codemirror_rs::stream_parser::utf16::{RegExp, RegExpMatch, StringStream};
use serde_json::{Value, json};

#[test]
fn legacy_mixed_classes_do_not_fold_non_ascii_to_ascii() {
    replay(include_str!(
        "fixtures/stream_parser_legacy_mixed_classes.jsonl"
    ));
}

#[test]
fn escaped_punctuation_keeps_legacy_ascii_class_folding() {
    replay(include_str!(
        "fixtures/stream_parser_legacy_class_punctuation.jsonl"
    ));
}

fn replay(fixture: &str) {
    for row in fixture.lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let mut regex = RegExp::new(
            case["source"].as_str().unwrap(),
            case["flags"].as_str().unwrap(),
        )
        .unwrap_or_else(|error| panic!("{error}: {row}"));
        regex.last_index = case["lastIndex"].as_i64().unwrap() as isize;
        let line: Vec<_> = case["text"].as_str().unwrap().encode_utf16().collect();
        let mut stream = StringStream::new(&line, NonZeroUsize::new(4).unwrap(), 2);
        stream.pos = case["pos"].as_i64().unwrap() as isize;
        stream.start_token();
        let result = match stream.match_regex(&mut regex, case["consume"].as_bool().unwrap()) {
            Some(RegExpMatch::Single(matched)) => {
                let mut result = vec![json!(matched.index())];
                result.extend(matched.captures().map(|text| json!(text.map(decode))));
                json!(result)
            }
            Some(RegExpMatch::Global(matches)) => {
                json!(matches.into_iter().map(decode).collect::<Vec<_>>())
            }
            None => Value::Null,
        };
        assert_eq!(result, case["result"], "{row}");
        assert_eq!(json!(stream.pos), case["end"], "{row}");
        assert_eq!(json!(regex.last_index), case["lastAfter"], "{row}");
        if let Some(current) = case.get("current") {
            assert_eq!(&json!(decode(stream.current())), current, "{row}");
        }
    }
}

fn decode(text: &[u16]) -> String {
    String::from_utf16(text).unwrap()
}
