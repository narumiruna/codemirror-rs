//! Frozen `StringStream.match` results from @codemirror/streamparser 6.0.0
//! and Node 26.10.0. Replaying these cases does not require JavaScript.

use std::{collections::HashMap, num::NonZeroUsize};

use codemirror_rs::stream_parser::utf16::{RegExp, RegExpError, RegExpMatch, StringStream};
use serde_json::{Value, json};

#[test]
fn v_character_property_sets_fold_before_set_operations() {
    let mut differences = Vec::new();
    let mut regexes = HashMap::new();
    for row in include_str!("fixtures/stream_parser_v_character_property_sets.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let source: Vec<u16> = serde_json::from_value(case["source"].clone()).unwrap();
        let flags = case["flags"].as_str().unwrap();
        let regex = regexes
            .entry((source.clone(), flags.to_owned()))
            .or_insert_with(|| RegExp::new_utf16(&source, flags));
        let actual = if case["invalid"] == true {
            if matches!(regex, Err(RegExpError::Pattern(_))) {
                continue;
            }
            json!({"invalid": false})
        } else if let Ok(regex) = regex {
            regex.last_index = case["lastIndex"].as_i64().unwrap() as isize;
            let line: Vec<u16> = serde_json::from_value(case["text"].clone()).unwrap();
            let mut stream = StringStream::new(&line, NonZeroUsize::new(4).unwrap(), 2);
            stream.pos = case["pos"].as_i64().unwrap() as isize;
            stream.start_token();
            let result = match stream.match_regex(regex, case["consume"].as_bool().unwrap()) {
                Some(RegExpMatch::Single(matched)) => json!({
                    "captures": matched.captures().collect::<Vec<_>>(),
                    "index": matched.index(),
                    "indices": matched.indices().unwrap().map(range_pair).collect::<Vec<_>>(),
                    "namedIndices": matched.named_indices().into_iter().flatten()
                        .map(|(name, range)| (name, range_pair(range))).collect::<Vec<_>>(),
                }),
                Some(RegExpMatch::Global(matches)) => json!(matches),
                None => Value::Null,
            };
            json!({"result": result, "end": stream.pos, "lastAfter": regex.last_index, "current": stream.current()})
        } else {
            json!({"error": regex.as_ref().unwrap_err().to_string()})
        };
        if actual
            .as_object()
            .unwrap()
            .iter()
            .any(|(key, value)| &case[key] != value)
        {
            differences.push(format!(
                "/{}/{flags} on {:?} (pos {}, lastIndex {}, consume {}): expected {}; got {actual}",
                String::from_utf16_lossy(&source),
                case["text"],
                case["pos"],
                case["lastIndex"],
                case["consume"],
                json!({"result": case["result"], "end": case["end"], "lastAfter": case["lastAfter"],
                    "current": case["current"], "invalid": case["invalid"]}),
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

fn range_pair(range: Option<std::ops::Range<usize>>) -> Option<[usize; 2]> {
    range.map(|range| [range.start, range.end])
}
