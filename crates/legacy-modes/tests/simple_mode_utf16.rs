use std::num::NonZeroUsize;

use codemirror_legacy_modes::{
    LegacyMode,
    legacy_modes::simple_mode::{
        SimpleModeOptions, SimpleRule, SimpleToken, SimpleTokenValue, simple_mode,
    },
};
use codemirror_stream_parser::stream_parser::{StreamParser, Tokenizer};
use serde_json::{Value, json};

#[test]
fn factor_number_lookahead_counts_utf16_units() {
    check_bundled("factor");
}

#[test]
fn wast_opcode_wildcard_matches_one_utf16_unit() {
    check_bundled("wast");
}

#[test]
fn nsis_number_wildcard_matches_one_utf16_unit() {
    check_bundled("nsis");
}

fn check_bundled(name: &str) {
    let mode =
        LegacyMode::from_export(&format!("@codemirror/legacy-modes/mode/{name}"), name).unwrap();
    for case in cases(name) {
        check_bytes(&mode, &case);
        let source = case["source"].as_str().unwrap();
        let units = source.encode_utf16().collect::<Vec<_>>();
        let doc = mode
            .parse_utf16(
                codemirror_state::utf16::Text::from_units(&units).unwrap(),
                Default::default(),
            )
            .unwrap();
        let raw = doc
            .raw_tokens()
            .unwrap()
            .into_iter()
            .map(|t| json!([t.range.start, t.range.end, t.style]))
            .collect::<Vec<_>>();
        assert_eq!(json!(raw), case["tokens"]);
    }
}

#[test]
fn factory_applies_unicode_flag_to_matching_and_dedent_lookahead() {
    let styled = |regex, style: &str| SimpleRule {
        token: SimpleToken::Style(style.into()),
        ..SimpleRule::new(regex)
    };
    let mode = simple_mode(
        [(
            "start",
            vec![
                SimpleRule {
                    token: SimpleToken::Groups(vec![
                        Some("string".into()),
                        Some("punctuation".into()),
                    ]),
                    ..SimpleRule::new(r"(?<head>..)(!)")
                },
                SimpleRule {
                    token: SimpleToken::Callback(Box::new(|matched| {
                        let style = if matched.get(0) == Some("😀?") {
                            assert_eq!(
                                matched.captures().collect::<Vec<_>>(),
                                [Some("😀?"), None, None, Some("?")]
                            );
                            assert_eq!(matched.named("half"), None);
                            "tag"
                        } else {
                            assert_eq!(matched.get(1), Some("A"));
                            assert_eq!(matched.named("half"), Some("A"));
                            "attribute"
                        };
                        SimpleTokenValue::Groups(vec![Some(style.into())])
                    })),
                    ..SimpleRule::new(r"(?<half>.)(.)(\?)")
                },
                styled("😀+x", "keyword"),
                SimpleRule {
                    unicode: true,
                    ..styled("🦀+x", "atom")
                },
                styled("(?:😀)+y", "builtin"),
                SimpleRule {
                    indent: true,
                    ..SimpleRule::new(r"\{")
                },
                SimpleRule {
                    dedent: true,
                    ..SimpleRule::new(r".{2}z$")
                },
            ],
        )],
        SimpleModeOptions::default(),
    )
    .unwrap();
    for case in cases("factory") {
        check_bytes(&mode, &case);
        let units = case["source"]
            .as_str()
            .unwrap()
            .encode_utf16()
            .collect::<Vec<_>>();
        let mut stream =
            codemirror_stream_parser::utf16::StringStream::new(&units, 4.try_into().unwrap(), 2);
        let mut state = mode.start_state(2);
        let mut tokens = Vec::new();
        while !stream.eol() {
            stream.start_token();
            let style = mode.token_utf16(&mut stream, &mut state);
            assert!(stream.pos > stream.start);
            tokens.push(json!([stream.start, stream.pos, style]));
        }
        assert_eq!(json!(tokens), case["tokens"]);
        assert_eq!(
            json!(["😀z", "éz", ")"].map(|s| mode.indent(&state, s, 2))),
            case["indents"]
        );
    }
}

fn cases(name: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/simple_mode_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |case| case["name"] == name)
}

fn check_bytes(mode: &impl StreamParser, case: &Value) {
    let source = case["source"].as_str().unwrap();
    let mut tokenizer = Tokenizer::new(mode, source, NonZeroUsize::new(4).unwrap(), 2);
    let tokens = tokenizer
        .by_ref()
        .map(|token| token.map(|t| json!([t.range.start, t.range.end, t.style])))
        .collect::<Result<Vec<_>, _>>();
    if case["byteTokens"].is_null() {
        assert!(matches!(
            tokens,
            Err(codemirror_stream_parser::TokenizeError::NoProgress { .. })
        ));
        return;
    }
    assert_eq!(
        json!(tokens.unwrap()),
        case["byteTokens"],
        "tokens for {source:?}"
    );
    let indents = ["😀z", "éz", ")"].map(|after| mode.indent(tokenizer.state(), after, 2));
    assert_eq!(json!(indents), case["indents"], "indents after {source:?}");
}
