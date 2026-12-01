//! The browser capture in `fixtures/shell_supplementary_prefix.mjs` replays
//! the pinned stock Shell tokenizer against these inputs as plain text.

use codemirror_language::{StreamDocument, StreamSettings, highlight::TagModifier};
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/shell_supplementary_prefix.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn matches_pinned_shell_tokens_after_supplementary_prefixes() {
    let settings = StreamSettings::default();
    for case in cases() {
        let source = case["source"].as_str().unwrap();
        let tokens: Vec<_> = Tokenizer::new(
            &LegacyMode::Shell,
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
fn editing_a_shell_prefix_updates_definition_highlights() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let source = bmp["source"].as_str().unwrap();
    let start = source.find('β').unwrap();
    let mut doc = LegacyMode::Shell
        .language()
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();

    let check = |doc: &StreamDocument<'_, LegacyMode>, case: &Value| {
        let source = doc.text().as_str();
        assert_eq!(source, case["source"].as_str().unwrap());
        let spans: Vec<_> = doc
            .tokens(0..source.len())
            .unwrap()
            .filter(|span| {
                span.tags.iter().any(|tag| {
                    tag.name() == "variableName"
                        && tag.modifiers().contains(&TagModifier::Definition)
                })
            })
            .map(|span| json!([span.range.start, span.range.end, "def"]))
            .collect();
        let expected: Vec<_> = case["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|token| token[2] == "def")
            .cloned()
            .collect();
        assert_eq!(spans, expected, "{}", case["id"]);
    };
    check(&doc, &bmp);
    for (old, new, case) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
        let edit =
            ChangeSet::single(Change::new(start..start + old.len_utf8(), new.to_string())).unwrap();
        doc.apply_changes(&edit).unwrap();
        check(&doc, case);
    }
}
