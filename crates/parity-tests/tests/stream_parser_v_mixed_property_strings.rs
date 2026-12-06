//! Frozen `StringStream.match` results from @codemirror/streamparser 6.0.0
//! and Node 26.10.0. See `fixtures/stream_parser_v_mixed_property_strings.mjs`.

use std::{collections::HashMap, num::NonZeroUsize, ops::Range};

use codemirror_rs::stream_parser::utf16::{RegExp, RegExpError, RegExpMatch, StringStream};
use serde_json::{Value, json};

#[test]
fn v_unicode_properties_compose_in_bounded_sets() {
    let mut differences = Vec::new();
    let mut regexes = HashMap::new();
    for row in include_str!("fixtures/stream_parser_v_mixed_property_strings.jsonl").lines() {
        let case: Value = serde_json::from_str(row).unwrap();
        let source: Vec<u16> = serde_json::from_value(case["source"].clone()).unwrap();
        let flags = case["flags"].as_str().unwrap();
        let regex = regexes
            .entry((source.clone(), flags.to_owned()))
            .or_insert_with(|| RegExp::new_utf16(&source, flags));
        let (expected, actual) = if case["invalid"] == true {
            (
                json!(true),
                json!(matches!(regex, Err(RegExpError::Pattern(_)))),
            )
        } else {
            let expected = json!({"result": case["result"], "end": case["end"],
                "lastAfter": case["lastAfter"], "current": case["current"]});
            let actual = match regex {
                Ok(regex) => replay(regex, &case),
                Err(error) => json!({"error": error.to_string()}),
            };
            (expected, actual)
        };
        if actual != expected {
            differences.push(format!(
                "/{}/{flags} on {} (pos {}, lastIndex {}, consume {}): expected {expected}; got {actual}",
                String::from_utf16_lossy(&source), case["text"], case["pos"], case["lastIndex"], case["consume"],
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

#[test]
fn v_modifier_lookbehind_matches_every_pinned_pair_and_boundary() {
    let ranges: Vec<[u32; 2]> = serde_json::from_str(include_str!(
        "fixtures/stream_parser_emoji_modifier_bases.json"
    ))
    .unwrap();
    let candidates = ranges.iter().flat_map(|&[start, end]| {
        (start..=end)
            .map(|base| (base, true))
            .chain([(start - 1, false), (end + 1, false)])
    });
    let mut matched = 0;
    for [source, flags] in [
        [r"^.*(?<=(\p{RGI_Emoji_Modifier_Sequence}))!$", "dv"],
        [r"^.*(?<=(\p{RGI_Emoji_Modifier_Sequence}))!$", "div"],
        [r"^.*(?<=([\p{RGI_Emoji_Modifier_Sequence}]))!$", "dv"],
        [r"^.*(?<=([\p{RGI_Emoji_Modifier_Sequence}]))!$", "div"],
    ] {
        let mut regex = RegExp::new(source, flags).unwrap();
        for (base, valid) in candidates.clone() {
            let base = char::from_u32(base).unwrap();
            for tone in (0x1f3fb..=0x1f3ff).map(|code| char::from_u32(code).unwrap()) {
                for (text, found) in [([base, tone, '!'], valid), ([tone, base, '!'], false)] {
                    let line: Vec<u16> = text
                        .into_iter()
                        .flat_map(|ch| {
                            let mut scratch = [0; 2];
                            let units = ch.encode_utf16(&mut scratch);
                            let length = units.len();
                            scratch.into_iter().take(length)
                        })
                        .collect();
                    let mut stream = StringStream::new(&line, NonZeroUsize::new(4).unwrap(), 2);
                    let result = stream.match_regex(&mut regex, true);
                    assert_eq!(result.is_some(), found, "{flags}: {text:?}");
                    if let Some(RegExpMatch::Single(result)) = result {
                        assert_eq!(
                            result.indices().unwrap().nth(1),
                            Some(Some(0..line.len() - 1))
                        );
                        assert_eq!(stream.pos, line.len() as isize);
                        matched += 1;
                    }
                }
            }
        }
    }
    assert_eq!(matched, 4 * 665);
}

#[test]
fn v_basic_emoji_lookbehind_matches_each_pinned_singleton_and_variant() {
    let ranges: [Vec<[u32; 2]>; 2] = serde_json::from_str(include_str!(
        "fixtures/stream_parser_basic_emoji_parts.json"
    ))
    .unwrap();
    let mut matches = 0;
    for atom in [r"\p{Basic_Emoji}", r"[\p{Basic_Emoji}]"] {
        for flags in ["dv", "div"] {
            let mut regex = RegExp::new(&format!(r"^.*(?<=({atom}))!$"), flags).unwrap();
            for (branches, suffix) in ranges.iter().zip(["!", "\u{fe0f}!"]) {
                for &[start, end] in branches {
                    let probes = (start..=end)
                        .map(|cp| (cp, true))
                        .chain([(start - 1, false), (end + 1, false)]);
                    for (cp, valid) in probes {
                        let input = format!("{}{suffix}", char::from_u32(cp).unwrap());
                        let units = input.encode_utf16().collect::<Vec<_>>();
                        let mut stream =
                            StringStream::new(&units, NonZeroUsize::new(4).unwrap(), 2);
                        let result = stream.match_regex(&mut regex, true);
                        assert_eq!(result.is_some(), valid, "{flags}: {atom} at U+{cp:04X}");
                        if let Some(RegExpMatch::Single(result)) = result {
                            assert_eq!(
                                result.indices().unwrap().nth(1),
                                Some(Some(0..units.len() - 1))
                            );
                            matches += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(matches, 4 * (1193 + 207));
}

fn replay(regex: &mut RegExp, case: &Value) -> Value {
    regex.last_index = case["lastIndex"].as_i64().unwrap() as isize;
    let line: Vec<u16> = serde_json::from_value(case["text"].clone()).unwrap();
    let mut stream = StringStream::new(&line, NonZeroUsize::new(4).unwrap(), 2);
    stream.pos = case["pos"].as_i64().unwrap() as isize;
    stream.start_token();
    let range_pair = |range: Option<Range<usize>>| range.map(|range| [range.start, range.end]);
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
}
