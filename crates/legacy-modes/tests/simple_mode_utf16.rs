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
        check(&mode, &case);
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
        check(&mode, &case);
    }
}

fn cases(name: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/simple_mode_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |case| case["name"] == name)
}

fn check(mode: &impl StreamParser, case: &Value) {
    let source = case["source"].as_str().unwrap();
    let mut tokenizer = Tokenizer::new(mode, source, NonZeroUsize::new(4).unwrap(), 2);
    let tokens = tokenizer
        .by_ref()
        .map(|token| {
            let token = token.unwrap();
            json!([token.range.start, token.range.end, token.style])
        })
        .collect::<Vec<_>>();
    assert_eq!(json!(tokens), case["tokens"], "tokens for {source:?}");
    let indents = ["😀z", "éz", ")"].map(|after| mode.indent(tokenizer.state(), after, 2));
    assert_eq!(json!(indents), case["indents"], "indents after {source:?}");
}
