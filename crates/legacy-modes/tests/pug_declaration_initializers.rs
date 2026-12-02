//! Pinned Pug attribute boundaries after JavaScript declarations with and without initializers.

use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/pug_declaration_initializers.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn matches_pinned_pug_attribute_boundaries_after_declarations() {
    let settings = StreamSettings::default();
    let mut diffs = Vec::new();
    for case in cases() {
        let source = case["source"].as_str().unwrap();
        let actual: Vec<_> = Tokenizer::new(
            &LegacyMode::Pug,
            source,
            settings.tab_size,
            settings.indent_unit,
        )
        .map(Result::unwrap)
        .filter(|token| token.style.as_deref() == Some("attribute"))
        .map(|token| json!([token.range.start, token.range.end]))
        .collect();
        if json!(actual) != case["attributes"] {
            diffs.push(format!(
                "{}: expected {}, got {:?}",
                case["id"], case["attributes"], actual,
            ));
        }
    }
    assert!(diffs.is_empty(), "\n{}", diffs.join("\n"));
}

#[test]
fn editing_a_pug_initializer_updates_attribute_highlighting_on_the_next_line() {
    let invalid = cases().find(|case| case["id"] == "edit-invalid").unwrap();
    let valid = cases().find(|case| case["id"] == "edit-valid").unwrap();
    let source = invalid["source"].as_str().unwrap();
    let at = source.find("value;").unwrap() + "value".len();
    let mut doc = LegacyMode::Pug
        .language()
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();
    let check = |doc: &StreamDocument<'_, LegacyMode>, case: &Value| {
        let source = doc.text().as_str();
        assert_eq!(source, case["source"].as_str().unwrap());
        let attributes: Vec<_> = doc
            .tokens(0..source.len())
            .unwrap()
            .filter(|token| token.tags.iter().any(|tag| tag.name() == "attributeName"))
            .map(|token| json!([token.range.start, token.range.end]))
            .collect();
        assert_eq!(json!(attributes), case["attributes"], "{}", case["id"]);
    };
    check(&doc, &invalid);
    let initializer = " = 1";
    for (end, replacement, expected) in [
        (at, initializer, &valid),
        (at + initializer.len(), "", &invalid),
    ] {
        let changes = ChangeSet::single(Change::new(at..end, replacement)).unwrap();
        doc.apply_changes(&changes).unwrap();
        check(&doc, expected);
    }
}
