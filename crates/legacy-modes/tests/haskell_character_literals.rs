use codemirror_language::StreamSettings;
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::Tokenizer;
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/haskell_character_literals.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn matches_pinned_haskell_character_literal_tokens() {
    let settings = StreamSettings::default();
    let mut mismatches = Vec::new();
    for case in cases() {
        let source = case["source"].as_str().unwrap();
        let tokens: Vec<_> = Tokenizer::new(
            &LegacyMode::Haskell,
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
        let expected = case["tokens"].as_array().unwrap();
        if let Some(i) =
            (0..tokens.len().max(expected.len())).find(|&i| tokens.get(i) != expected.get(i))
        {
            mismatches.push(format!(
                "{} token {i}: expected {:?}, got {:?}",
                case["id"],
                expected.get(i),
                tokens.get(i)
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn editing_a_haskell_character_literal_updates_highlighting() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let non_bmp = cases().find(|case| case["id"] == "edit-non-bmp").unwrap();
    let source = bmp["source"].as_str().unwrap();
    let at = source.find('β').unwrap();
    let language = LegacyMode::Haskell.language();
    let mut doc = language
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();
    for (from, to, expected) in [('β', '🧪', &non_bmp), ('🧪', 'β', &bmp)] {
        let changes =
            ChangeSet::single(Change::new(at..at + from.len_utf8(), to.to_string())).unwrap();
        doc.apply_changes(&changes).unwrap();
        assert_eq!(doc.text().as_str(), expected["source"].as_str().unwrap());

        let pinned = expected["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|token| token[0] == json!(at - 1))
            .unwrap();
        let tag = match pinned[2].as_str().unwrap() {
            "error" => "invalid",
            "string" => "string",
            style => panic!("unexpected pinned style: {style}"),
        };
        let end = pinned[1].as_u64().unwrap().try_into().unwrap();
        let span = at - 1..end;
        let mut tokens = doc.tokens(span.clone()).unwrap();
        let token = tokens.next().unwrap();
        assert_eq!(token.range, span);
        assert_eq!(
            token.tags.iter().map(|tag| tag.name()).collect::<Vec<_>>(),
            [tag]
        );
        assert!(tokens.next().is_none());
    }
}
