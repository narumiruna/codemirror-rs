//! Pinned Jinja2 line-statement replay: see `fixtures/jinja2_line_keyword_columns.mjs`.

use codemirror_language::{StreamDocument, StreamSettings};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/jinja2_line_keyword_columns.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn line_statement_keyword_uses_pinned_utf16_columns() {
    let settings = StreamSettings::default();
    for case in cases() {
        let source = case["source"].as_str().unwrap();
        let tokens: Vec<_> = Tokenizer::new(
            &LegacyMode::Jinja2,
            source,
            settings.tab_size,
            settings.indent_unit,
        )
        .map(|token| {
            let token = token.unwrap();
            assert_eq!(token.text, &source[token.range.clone()]);
            json!([token.range.start, token.range.end, token.style])
        })
        .collect();
        assert_eq!(json!(tokens), case["tokens"], "{}", case["id"]);
    }
}

#[test]
fn editing_a_line_statement_prefix_updates_keyword_highlights() {
    fn check(doc: &StreamDocument<'_, LegacyMode>, case: &Value) {
        let source = doc.text().as_str();
        assert_eq!(source, case["source"].as_str().unwrap());
        let actual: Vec<_> = doc
            .tokens(0..source.len())
            .unwrap()
            .filter(|span| span.tags.iter().any(|tag| tag.name() == "keyword"))
            .map(|span| json!([span.range.start, span.range.end, "keyword"]))
            .collect();
        let expected: Vec<_> = case["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|token| token[2] == "keyword")
            .cloned()
            .collect();
        assert_eq!(actual, expected, "{}", case["id"]);
    }

    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let source = bmp["source"].as_str().unwrap();
    let start = source.find('β').unwrap();
    let mut doc = LegacyMode::Jinja2
        .language()
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();

    check(&doc, &bmp);
    for (old, new, expected) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
        let edit = Change::new(start..start + old.len_utf8(), new.to_string());
        doc.apply_changes(&ChangeSet::single(edit).unwrap())
            .unwrap();
        check(&doc, expected);
    }
}
