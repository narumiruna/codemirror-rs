use codemirror_language::StreamSettings;
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/cmake_supplementary_prefix.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn matches_pinned_cmake_tokens_after_supplementary_prefixes() {
    let settings = StreamSettings::default();
    for case in cases() {
        let source = case["source"].as_str().unwrap();
        let tokens: Vec<_> = Tokenizer::new(
            &LegacyMode::CMake,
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
fn editing_a_cmake_prefix_updates_the_definition_highlight() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let source = bmp["source"].as_str().unwrap();
    let language = LegacyMode::CMake.language();
    let mut doc = language
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();
    let at = source.find('β').unwrap();
    let mut check = |previous: Option<char>, expected: &Value| {
        let source = expected["source"].as_str().unwrap();
        if let Some(previous) = previous {
            let prefix = source[at..].chars().next().unwrap();
            let change = Change::new(at..at + previous.len_utf8(), prefix.to_string());
            doc.apply_changes(&ChangeSet::single(change).unwrap())
                .unwrap();
        }
        assert_eq!(doc.text().as_str(), source);
        let end = at + source[at..].find('(').unwrap();
        let spans: Vec<_> = doc
            .tokens(at..end)
            .unwrap()
            .map(|span| json!([span.range.start, span.range.end]))
            .collect();
        let token = expected["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|token| token[2] == "def")
            .unwrap();
        assert_eq!(spans, [json!([token[0], token[1]])], "{}", expected["id"]);
    };
    check(None, &bmp);
    check(Some('β'), &supplementary);
    check(Some('🧪'), &bmp);
}
