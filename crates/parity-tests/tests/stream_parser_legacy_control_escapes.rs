//! Replay Annex B control escapes using the pinned UTF-16 `StringStream`.

use std::num::NonZeroUsize;

use codemirror_rs::stream_parser::utf16::{RegExp, RegExpMatch, StringStream};
use serde_json::{Value, json};

#[test]
fn legacy_control_escapes_preserve_match_and_cursor_behavior() {
    let mut mismatches = Vec::new();
    for row in include_str!("fixtures/stream_parser_legacy_control_escapes.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let regex = RegExp::new(
            case["source"].as_str().unwrap(),
            case["flags"].as_str().unwrap(),
        );
        if case["invalid"] == true {
            if regex.is_ok() {
                mismatches.push(format!("unexpected valid pattern: {row}"));
            }
            continue;
        }
        let mut regex = match regex {
            Ok(regex) => regex,
            Err(error) => {
                mismatches.push(format!("{error}: {row}"));
                continue;
            }
        };
        regex.last_index = case["lastIndex"].as_i64().unwrap() as isize;
        let line: Vec<_> = case["text"].as_str().unwrap().encode_utf16().collect();
        let mut stream = StringStream::new(&line, NonZeroUsize::new(4).unwrap(), 2);
        stream.pos = case["pos"].as_i64().unwrap() as isize;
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
        let actual = json!([result, stream.pos, regex.last_index]);
        let expected = json!([case["result"], case["end"], case["lastAfter"]]);
        if actual != expected {
            mismatches.push(format!("got {actual}, expected {expected}: {row}"));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

fn decode(text: &[u16]) -> String {
    String::from_utf16(text).unwrap()
}
