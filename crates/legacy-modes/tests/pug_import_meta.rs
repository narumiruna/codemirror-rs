use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn pug() -> LegacyMode {
    LegacyMode::from_export("@codemirror/legacy-modes/mode/pug", "pug").unwrap()
}

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/pug_import_meta.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn matches_pinned_pug_attribute_boundaries() {
    let mode = pug();
    let settings = StreamSettings::default();
    for case in cases() {
        let source = case["source"].as_str().unwrap();
        let tokens: Vec<_> = Tokenizer::new(&mode, source, settings.tab_size, settings.indent_unit)
            .map(|token| {
                let token = token.unwrap();
                json!([token.range.start, token.range.end, token.style])
            })
            .collect();
        assert_eq!(json!(tokens), case["tokens"], "{}", case["id"]);
    }
}

#[test]
fn editing_import_meta_updates_attributes_on_the_next_line() {
    let before = cases().find(|case| case["id"] == "edit-before").unwrap();
    let after = cases().find(|case| case["id"] == "edit-after").unwrap();
    let source = before["source"].as_str().unwrap();
    let mut doc = pug()
        .language()
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();
    check_attributes(&doc, &before);

    let start = source.find("import").unwrap();
    let edit = ChangeSet::single(Change::new(start..start + "import".len(), "config")).unwrap();
    doc.apply_changes(&edit).unwrap();
    check_attributes(&doc, &after);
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
