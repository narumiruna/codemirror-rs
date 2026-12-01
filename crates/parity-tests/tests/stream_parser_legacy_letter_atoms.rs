//! Pinned StringStream atom compatibility across native regexp modes.

use std::num::NonZeroUsize;

use codemirror_rs::stream_parser::utf16::{RegExp, RegExpMatch, StringStream};
use serde_json::{Value, json};

#[test]
fn legacy_atom_matching_uses_ecmascript_case_pairs() {
    let decode = |units: &[u16]| String::from_utf16(units).unwrap();
    for row in include_str!("fixtures/stream_parser_legacy_letter_atoms.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let mut regex = RegExp::new(
            case["source"].as_str().unwrap(),
            case["flags"].as_str().unwrap(),
        )
        .unwrap_or_else(|error| panic!("{error}: {row}"));
        if !case["units"].is_null() {
            let matches: Vec<_> = (0..=u16::MAX)
                .filter(|&unit| {
                    StringStream::new(&[unit], NonZeroUsize::new(4).unwrap(), 2)
                        .match_regex(&mut regex, false)
                        .is_some()
                })
                .collect();
            assert_eq!(json!(matches), case["units"], "{row}");
            continue;
        }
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
        assert_eq!(result, case["result"], "{row}");
        assert_eq!(json!(stream.pos), case["end"], "{row}");
        assert_eq!(json!(regex.last_index), case["lastAfter"], "{row}");
    }
}
