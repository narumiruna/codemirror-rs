//! Indentation from the pinned SPARQL and Turtle modes, including StreamLanguage.

use std::num::NonZeroUsize;

use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use serde_json::Value;

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/rdf_pattern_indent.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn mode(case: &Value) -> LegacyMode {
    match case["name"].as_str().unwrap() {
        "sparql" => LegacyMode::Sparql,
        "turtle" => LegacyMode::Turtle,
        name => panic!("unexpected mode: {name}"),
    }
}

fn usize_at(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn parse(case: &Value) -> StreamDocument<'static, LegacyMode> {
    mode(case)
        .language()
        .parse(
            Text::new(case["source"].as_str().unwrap()),
            StreamSettings {
                tab_size: NonZeroUsize::new(usize_at(&case["tabSize"])).unwrap(),
                indent_unit: usize_at(&case["unit"]),
            },
        )
        .unwrap()
}

fn mismatches(doc: &StreamDocument<'_, LegacyMode>, case: &Value) -> Vec<String> {
    case["indents"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| {
            let pos = usize_at(&row[0]);
            let expected = usize_at(&row[1]);
            let actual = doc.indentation(pos, Default::default()).unwrap();
            (actual != Some(expected)).then(|| {
                format!(
                    "{} {} at byte {pos}: expected {expected}, got {actual:?}",
                    case["name"], case["id"]
                )
            })
        })
        .collect()
}

#[test]
fn matches_pinned_rdf_group_and_pattern_indentation() {
    let diffs: Vec<_> = cases()
        .flat_map(|case| mismatches(&parse(&case), &case))
        .collect();
    assert!(diffs.is_empty(), "\n{}", diffs.join("\n"));
}

#[test]
fn editing_and_repairing_a_string_recomputes_nested_alignment() {
    for bmp in cases().filter(|case| case["id"] == "edit-bmp") {
        let supplementary = cases()
            .find(|case| case["name"] == bmp["name"] && case["id"] == "edit-supplementary")
            .unwrap();
        let from = bmp["source"].as_str().unwrap().find('β').unwrap();
        let mut doc = parse(&bmp);
        for (old, new, expected) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
            let change = Change::new(from..from + old.len_utf8(), new.to_string());
            doc.apply_changes(&ChangeSet::single(change).unwrap())
                .unwrap();
            assert_eq!(doc.text().as_str(), expected["source"].as_str().unwrap());
            let diffs = mismatches(&doc, expected);
            assert!(diffs.is_empty(), "\n{}", diffs.join("\n"));
        }
    }
}
