use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/pug_jump_targets.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn matches_pinned_pug_jump_target_attribute_boundaries() {
    let settings = StreamSettings::default();
    let mismatches: Vec<_> = cases()
        .filter_map(|case| {
            let source = case["source"].as_str().unwrap();
            let actual: Vec<_> = Tokenizer::new(
                &LegacyMode::Pug,
                source,
                settings.tab_size,
                settings.indent_unit,
            )
            .map(|token| {
                let token = token.unwrap();
                json!([token.range.start, token.range.end, token.style])
            })
            .collect();
            let expected = case["tokens"].as_array().unwrap();
            let first_diff = actual.iter().zip(expected).position(|(a, e)| a != e);
            let index = first_diff.or_else(|| {
                (actual.len() != expected.len()).then_some(actual.len().min(expected.len()))
            })?;
            Some(format!(
                "{} token {index}: expected {:?}, got {:?}",
                case["id"],
                expected.get(index),
                actual.get(index)
            ))
        })
        .collect();
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn editing_a_continue_label_updates_the_next_line() {
    let invalid = cases()
        .find(|case| case["id"] == "edit-missing-label")
        .unwrap();
    let valid = cases()
        .find(|case| case["id"] == "edit-resolved-label")
        .unwrap();
    let source = invalid["source"].as_str().unwrap();
    let mut doc = LegacyMode::Pug
        .language()
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();
    check_attributes(&doc, &invalid);

    let start = source.find("missing;").unwrap();
    for (old, new, expected) in [("missing", "outer", &valid), ("outer", "missing", &invalid)] {
        let edit = ChangeSet::single(Change::new(start..start + old.len(), new)).unwrap();
        doc.apply_changes(&edit).unwrap();
        check_attributes(&doc, expected);
    }
}

fn check_attributes(doc: &StreamDocument<'_, LegacyMode>, case: &Value) {
    let source = doc.text().as_str();
    assert_eq!(source, case["source"].as_str().unwrap());
    let attributes: Vec<_> = doc
        .tokens(0..source.len())
        .unwrap()
        .filter(|token| token.tags.iter().any(|tag| tag.name() == "attributeName"))
        .map(|token| json!([token.range.start, token.range.end, "attribute"]))
        .collect();
    let expected: Vec<_> = case["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|token| token[2] == "attribute")
        .cloned()
        .collect();
    assert_eq!(attributes, expected, "{}", case["id"]);
}
