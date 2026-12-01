use codemirror_language::StreamSettings;
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/pug_escaped_labels.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn matches_pinned_pug_escaped_label_boundaries() {
    let settings = StreamSettings::default();
    let mut mismatches = Vec::new();
    for case in cases() {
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
        if let Some(index) = (0..actual.len().max(expected.len()))
            .find(|&index| actual.get(index) != expected.get(index))
        {
            mismatches.push(format!(
                "{} token {index}: expected {:?}, got {:?}",
                case["id"],
                expected.get(index),
                actual.get(index)
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn editing_a_pug_label_escape_updates_the_next_line() {
    let duplicate = cases().find(|case| case["id"] == "edit-duplicate").unwrap();
    let distinct = cases().find(|case| case["id"] == "edit-distinct").unwrap();
    let source = duplicate["source"].as_str().unwrap();
    let digit = source.find("006f").unwrap() + 3;
    let mut doc = LegacyMode::Pug
        .language()
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();
    let check = |doc: &codemirror_language::StreamDocument<'_, LegacyMode>, case: &Value| {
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
    };
    check(&doc, &duplicate);
    for (replacement, expected) in [("e", &distinct), ("f", &duplicate)] {
        doc.apply_changes(&ChangeSet::single(Change::new(digit..digit + 1, replacement)).unwrap())
            .unwrap();
        check(&doc, expected);
    }
}
