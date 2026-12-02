//! Replay post-NFKD UTF-16 transforms against pinned Search 6.7.3.

use std::{iter::FusedIterator, ops::Range, sync::Mutex};

use codemirror_rs::{
    EditError,
    utf16::{
        EditorSelection, EditorState, StateConfig, Text, TextInput,
        search::{LiteralQueryOptions, SearchCursor, SearchMatch, StateSearchCursor},
    },
};
use serde_json::{Value, json};

fn transform(name: &str, units: &[u16]) -> Vec<u16> {
    const HIGH: u16 = 0xd83e;
    const LOW: u16 = 0xdd80;
    match (name, units) {
        ("strip", _) => units
            .iter()
            .copied()
            .filter(|unit| !matches!(*unit, 0x2d | 0x0301))
            .collect(),
        ("contract", [0x61, 0x62]) => vec![0x6b], // ab -> k
        ("contract", [0x66, 0x66, 0x69]) => vec![0x71], // ffi -> q
        ("expand" | "append", _) => units
            .iter()
            .flat_map(|&unit| match (name, unit) {
                ("expand", 0xdf) => [Some(0x73), Some(0x73)],
                ("append", 0xdf) => [Some(0xdf), Some(0x73)],
                _ => [Some(unit), None],
            })
            .flatten()
            .collect(),
        ("surrogate", [HIGH, LOW]) => vec![HIGH, LOW + 1, 0x78],
        ("surrogate", [HIGH]) => vec![0x48],
        ("surrogate", [LOW]) => vec![0x4c],
        ("surrogate", [0x40]) => vec![HIGH],
        ("casing", [0x21]) => vec![0x039f, 0x03a3],
        ("casing", [0x3f]) => vec![0xff21],
        ("casing", [0x40]) => vec![HIGH, 0x039f, 0x03a3],
        ("empty", []) => vec![0x78],
        ("identity" | "contract" | "surrogate" | "casing" | "empty", _) => units.to_vec(),
        _ => panic!("unknown transform: {name}"),
    }
}

fn hits(mut cursor: impl FusedIterator<Item = SearchMatch>) -> Vec<Value> {
    let hits = cursor
        .by_ref()
        .map(|hit| json!([hit.range.start, hit.range.end, hit.precise]))
        .collect();
    assert!(cursor.next().is_none());
    hits
}

#[test]
fn custom_normalization_matches_pinned_inputs_hits_and_candidates() {
    let fixture = include_str!("fixtures/search_utf16_literal_normalizers.jsonl");
    for line in fixture.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["kind"] == "pin" {
            continue;
        }
        let name = row["name"].as_str().unwrap();
        let mapping = row["transform"].as_str().unwrap();
        let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let [from, to] = serde_json::from_value::<[usize; 2]>(row["range"].clone()).unwrap();
        let ignore_case = row["ignoreCase"] == true;
        let mut inputs = Vec::new();
        let normalize = |units: &[u16]| {
            inputs.push(units.to_vec());
            transform(mapping, units)
        };
        let candidates = Mutex::new(Vec::new());
        let actual = if row["stateAware"] == true {
            let caret: usize = serde_json::from_value(row["caret"].clone()).unwrap();
            let extra: Vec<u16> = serde_json::from_value(row["wordChars"].clone()).unwrap();
            let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
            let config = StateConfig::new(&separator, true)
                .with_word_characters(move |_, at| (at == caret).then(|| extra.as_slice().into()));
            let state = EditorState::new_with_config(
                TextInput::Text(&text),
                EditorSelection::single(caret, caret),
                config,
            )
            .unwrap();
            let reject: Vec<usize> = serde_json::from_value(row["reject"].clone()).unwrap();
            let test = |units: &[u16], original: &EditorState, range: Range<usize>| {
                assert!(std::ptr::eq(original, &state), "{name}");
                let mut candidates = candidates.lock().unwrap();
                let index = candidates.len();
                candidates.push(json!([
                    units,
                    range.start,
                    range.end,
                    original.selection().main().head()
                ]));
                !reject.contains(&index)
            };
            let options = LiteralQueryOptions {
                ignore_case,
                whole_word: row["wholeWord"] == true,
                test: Some(&test),
            };
            hits(
                StateSearchCursor::new_with_normalizer(
                    &state,
                    &query,
                    from..to,
                    options,
                    normalize,
                )
                .unwrap(),
            )
        } else {
            hits(
                SearchCursor::in_range_with_normalizer(
                    &text,
                    &query,
                    from..to,
                    ignore_case,
                    normalize,
                )
                .unwrap(),
            )
        };
        assert_eq!(json!(actual), row["hits"], "{name}: hits");
        assert_eq!(json!(inputs), row["inputs"], "{name}: callback inputs");
        assert_eq!(
            json!(candidates.into_inner().unwrap()),
            row["candidates"],
            "{name}: candidates"
        );
    }
}

#[test]
fn custom_normalizer_is_lazy_after_query_and_validates_range_first() {
    let text = Text::from_lines(&[&[0x61, 0x62]]).unwrap();
    for range in [Range { start: 2, end: 1 }, 1..3] {
        assert!(matches!(
            SearchCursor::in_range_with_normalizer(&text, &[], range, false, |_| {
                panic!("must validate before normalizing")
            }),
            Err(EditError::InvalidRange)
        ));
    }

    let inputs = Mutex::new(Vec::new());
    let mut cursor = SearchCursor::in_range_with_normalizer(&text, &[0x61], 0..2, false, |units| {
        inputs.lock().unwrap().push(units.to_vec());
        units.to_vec()
    })
    .unwrap();
    assert_eq!(*inputs.lock().unwrap(), [vec![0x61]]);
    assert_eq!(cursor.next().unwrap().range, 0..1);
    assert_eq!(*inputs.lock().unwrap(), [vec![0x61], vec![0x61]]);
}
