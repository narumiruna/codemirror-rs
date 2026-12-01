//! Frozen `StringStream.match` results from @codemirror/streamparser 6.0.0
//! and Node 26.10.0. Replaying these cases does not require JavaScript.

use std::num::NonZeroUsize;

use codemirror_rs::stream_parser::utf16::{RegExp, RegExpError, RegExpMatch, StringStream};
use serde_json::{Value, json};

#[test]
fn folded_set_operations_match_the_pinned_streamparser() {
    for row in include_str!("fixtures/stream_parser_folded_set_operations.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let regex = RegExp::new(
            case["source"].as_str().unwrap(),
            case["flags"].as_str().unwrap(),
        );
        if case["invalid"] == true {
            assert!(matches!(regex, Err(RegExpError::Pattern(_))), "{row}");
            continue;
        }
        let mut regex = regex.unwrap_or_else(|error| panic!("{error}: {row}"));
        regex.last_index = case["lastIndex"].as_i64().unwrap() as isize;
        let line: Vec<u16> = serde_json::from_value(case["text"].clone()).unwrap();
        let mut stream = StringStream::new(&line, NonZeroUsize::new(4).unwrap(), 2);
        stream.pos = case["pos"].as_i64().unwrap() as isize;
        let result = match stream.match_regex(&mut regex, case["consume"].as_bool().unwrap()) {
            Some(RegExpMatch::Single(matched)) => json!({
                "captures": matched.captures().collect::<Vec<_>>(),
                "index": matched.index(),
                "input": matched.input(),
                "indices": matched.indices().unwrap().map(range_pair).collect::<Vec<_>>(),
                "namedIndices": matched.named_indices().into_iter().flatten()
                    .map(|(name, range)| (name, range_pair(range))).collect::<Vec<_>>(),
            }),
            Some(RegExpMatch::Global(matches)) => json!(matches),
            None => Value::Null,
        };
        assert_eq!(result, case["result"], "{row}");
        assert_eq!(json!(stream.pos), case["end"], "{row}");
        assert_eq!(json!(regex.last_index), case["lastAfter"], "{row}");
    }
}

fn range_pair(range: Option<std::ops::Range<usize>>) -> Option<[usize; 2]> {
    range.map(|range| [range.start, range.end])
}
