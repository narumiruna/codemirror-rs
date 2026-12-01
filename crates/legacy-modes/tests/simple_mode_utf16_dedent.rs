//! Pinned `simpleMode` dedent lookahead across UTF-16 surrogate boundaries.

use codemirror_language::StreamSettings;
use codemirror_legacy_modes::legacy_modes::simple_mode::{SimpleMode, SimpleRule, simple_mode};
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::{StreamParser, Tokenizer};
use serde_json::Value;

fn mode() -> SimpleMode {
    let dedent = |pattern, unicode| SimpleRule {
        unicode,
        dedent: true,
        ..SimpleRule::new(pattern)
    };
    simple_mode(
        [(
            "start",
            vec![
                SimpleRule {
                    indent: true,
                    ..SimpleRule::new(r"\{")
                },
                dedent("🦀", true),
                dedent(r"[\uD800-\uDBFF]", false),
                dedent(r"[\uDC00-\uDFFF]", true),
                dedent(r"\]", false),
                SimpleRule {
                    dedent_if_line_start: Some(false),
                    ..dedent("!", false)
                },
            ],
        )],
        Default::default(),
    )
    .unwrap()
}

#[test]
fn raw_and_edited_document_dedent_keep_the_remaining_utf16_units() {
    let case: Value =
        serde_json::from_str(include_str!("fixtures/simple_mode_utf16_dedent.jsonl")).unwrap();
    let prefix = case["prefix"].as_str().unwrap();
    let settings = StreamSettings::default();
    let mode = mode();
    let mut tokenizer = Tokenizer::new(&mode, prefix, settings.tab_size, settings.indent_unit);
    tokenizer.by_ref().for_each(|token| {
        token.unwrap();
    });
    let language = self::mode().into_language();
    let mut doc = language.parse(Text::new(prefix), settings).unwrap();
    let from = prefix.len();
    let mut diffs = Vec::new();
    for query in case["queries"].as_array().unwrap() {
        let after = query[0].as_str().unwrap();
        let expected = serde_json::from_value(query[1].clone()).unwrap();
        let raw = mode.indent(tokenizer.state(), after, settings.indent_unit);
        let edit = Change::new(from..doc.text().len(), after);
        doc.apply_changes(&ChangeSet::single(edit).unwrap())
            .unwrap();
        let actual = doc.indentation(from, Default::default()).unwrap();
        if (raw, actual) != (expected, expected) {
            diffs.push(format!(
                "{after:?}: expected {expected:?}, got raw {raw:?}, edited document {actual:?}"
            ));
        }
    }
    assert!(diffs.is_empty(), "\n{}", diffs.join("\n"));
}
