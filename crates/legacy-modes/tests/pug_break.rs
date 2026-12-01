use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/pug_break.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn matches_pinned_pug_break_attribute_boundaries() {
    let settings = StreamSettings::default();
    for case in cases() {
        let source = case["source"].as_str().unwrap();
        let tokens: Vec<_> = Tokenizer::new(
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
        assert_eq!(json!(tokens), case["tokens"], "{}", case["id"]);
    }
}

#[test]
fn editing_a_break_target_updates_the_next_line() {
    let invalid = cases().find(|case| case["id"] == "edit-invalid").unwrap();
    let valid = cases().find(|case| case["id"] == "edit-valid").unwrap();
    let source = invalid["source"].as_str().unwrap();
    let mut doc = LegacyMode::Pug
        .language()
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();
    check_attributes(&doc, &invalid);

    let start = source.find("if (ok)").unwrap();
    for (old, new, expected) in [("if", "while", &valid), ("while", "if", &invalid)] {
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
