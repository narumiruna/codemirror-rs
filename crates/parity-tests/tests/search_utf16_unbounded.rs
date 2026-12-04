//! Replay the SHA-512-pinned CodeMirror Search oracle as exact UTF-16 units.

use codemirror_rs::utf16::{
    ChangeSet, EditorSelection, EditorState, StateConfig, Text, TextInput,
    search::{QueryCommand, RegExpCursor, SearchOptions, SearchQuery},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_utf16_unbounded.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn text(row: &Value) -> Text {
    let mut lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    if let Some([at, len]) =
        serde_json::from_value::<Option<[usize; 2]>>(row["pad"].clone()).unwrap()
    {
        lines[0].splice(at..at, std::iter::repeat_n(u16::from(b'x'), len));
    }
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

#[test]
fn cursor_matches_pinned_units_and_capture_slots() {
    let mut failures = Vec::new();
    for row in rows().filter(|row| row["matches"].is_array()) {
        let name = row["name"].as_str().unwrap();
        let doc = text(&row);
        let pattern: Vec<u16> = serde_json::from_value(row["pattern"].clone()).unwrap();
        let [from, to] = serde_json::from_value::<[usize; 2]>(row["range"].clone()).unwrap();
        let ignore_case = row["ignoreCase"] == true;
        match RegExpCursor::in_range(&doc, &pattern, from..to, ignore_case) {
            Ok(cursor) => {
                let hits: Vec<_> = cursor
                    .take(doc.len() + 2)
                    .map(|hit| json!([hit.range.start, hit.range.end, hit.captures]))
                    .collect();
                if hits != row["matches"].as_array().unwrap().as_slice() {
                    failures.push(format!("{name}: got {hits:?}, expected {}", row["matches"]));
                }
            }
            Err(err) => failures.push(format!("{name}: {err}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn rejects_pinned_invalid_patterns() {
    for key in [
        "invalidNamedCapture",
        "invalidScopedFlags",
        "invalidQuantifiedAssertion",
        "invalidProperty",
    ] {
        for row in rows().filter(|row| row[key].is_array()) {
            let pattern: Vec<u16> = serde_json::from_value(row[key].clone()).unwrap();
            let doc = Text::from_lines(&[&[97, 97, 98]]).unwrap();
            assert!(RegExpCursor::in_range(&doc, &pattern, 0..doc.len(), false).is_err());
        }
    }
}

#[test]
fn ascii_fold_agrees_with_the_ecmascript_character_sweep() {
    let oracle = rows().find(|row| row["asciiFold"].is_array()).unwrap();
    let groups: Vec<Vec<u32>> = serde_json::from_value(oracle["asciiFold"].clone()).unwrap();
    assert_eq!(groups.len(), 128);
    let candidates: Vec<_> = groups
        .iter()
        .flatten()
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();

    fn matched_points(input: &[u16], pattern: &str) -> Vec<u32> {
        let doc = Text::from_lines(&[input]).unwrap();
        let units: Vec<_> = pattern.encode_utf16().collect();
        RegExpCursor::in_range(&doc, &units, 0..doc.len(), true)
            .unwrap()
            .flat_map(|hit| {
                char::decode_utf16(hit.captures.into_iter().next().flatten().unwrap())
                    .map(|ch| ch.map_or_else(|err| u32::from(err.unpaired_surrogate()), u32::from))
            })
            .collect()
    }

    assert_eq!(
        matched_points(&unit_universe(), r"[\x00-\x7f]+"),
        candidates
    );

    let corpus: Vec<u16> = candidates
        .iter()
        .flat_map(|&point| {
            char::from_u32(point)
                .unwrap()
                .encode_utf16(&mut [0; 2])
                .to_vec()
        })
        .collect();
    for (ascii, expected) in groups.iter().enumerate() {
        assert_eq!(
            matched_points(&corpus, &format!(r"\x{ascii:02x}+")),
            *expected,
            "ASCII {ascii:#x}"
        );
    }
}

fn unit_universe() -> Vec<u16> {
    // Separate the high and low blocks so their adjacent units do not pair.
    let mut units: Vec<u16> = (0..0xdc00).chain([0xffff]).chain(0xdc00..=0xffff).collect();
    for point in 0x10000..=0x10ffff {
        units.extend_from_slice(char::from_u32(point).unwrap().encode_utf16(&mut [0; 2]));
    }
    units
}

#[test]
fn unbounded_properties_match_the_full_ecmascript_alphabet() {
    let doc = Text::from_lines(&[&unit_universe()]).unwrap();
    for row in rows().filter(|row| row["propertySweep"].is_string()) {
        let pattern = row["propertySweep"].as_str().unwrap();
        let ignore_case = row["ignoreCase"] == true;
        let units: Vec<_> = pattern.encode_utf16().collect();
        let ranges: Vec<_> = RegExpCursor::in_range(&doc, &units, 0..doc.len(), ignore_case)
            .unwrap()
            .map(|hit| [hit.range.start, hit.range.end])
            .collect();
        assert_eq!(
            json!(ranges),
            row["hits"],
            "{pattern}, ignore case: {ignore_case}"
        );
    }
}

fn wire(changes: &ChangeSet) -> Value {
    json!(
        changes
            .sections()
            .map(|(len, inserted)| match inserted {
                None => json!(len),
                Some(text) if text.is_empty() => json!([len]),
                Some(text) => {
                    let mut part = vec![json!(len)];
                    part.extend(text.to_lines().into_iter().map(|line| json!(line)));
                    json!(part)
                }
            })
            .collect::<Vec<_>>()
    )
}

#[test]
fn selection_windows_and_replacement_match_pinned_transactions() {
    for row in rows().filter(|row| row["action"].is_string()) {
        let name = row["name"].as_str().unwrap();
        let doc = text(&row);
        let [anchor, head] = serde_json::from_value::<[usize; 2]>(row["before"].clone()).unwrap();
        let state = EditorState::new_with_config(
            TextInput::Text(&doc),
            EditorSelection::single(anchor, head),
            StateConfig::new(&[], true),
        )
        .unwrap();
        let pattern: Vec<u16> = serde_json::from_value(row["pattern"].clone()).unwrap();
        let replacement: Vec<u16> = serde_json::from_value(row["replacement"].clone()).unwrap();
        let options = SearchOptions {
            regexp: true,
            case_sensitive: row["ignoreCase"] != true,
            ..SearchOptions::default()
        };
        let query = SearchQuery::from_input(&pattern, options).with_replacement(&replacement);
        assert!(query.is_valid(), "{name}: unsupported query");
        let action = match row["action"].as_str().unwrap() {
            "replaceAll" => QueryCommand::ReplaceAll,
            "findNext" => QueryCommand::FindNext,
            "findPrevious" => QueryCommand::FindPrevious,
            _ => unreachable!(),
        };
        let command = query
            .plan(&state, action)
            .unwrap_or_else(|err| panic!("{name}: {err}"))
            .unwrap_or_else(|| panic!("{name}: no command"));
        assert_eq!(wire(&command.transaction.changes), row["changes"], "{name}");
        let tx = command.transaction.apply(&state).unwrap();
        assert_eq!(json!(tx.state.text().to_lines()), row["result"], "{name}");
        let selected = tx.state.selection().main();
        assert_eq!(
            json!([selected.anchor(), selected.head()]),
            row["selection"],
            "{name}"
        );
        assert_eq!(wire(&tx.inverse), row["inverse"], "{name}");
        let undone = tx
            .state
            .update(&tx.inverse, Some(state.selection().clone()))
            .unwrap();
        assert_eq!(undone.state, state, "{name}");
    }
}
