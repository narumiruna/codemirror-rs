//! Compare package promotion boundaries to the pinned export, before edit,
//! after edit, and after repair. Never round a unit position to a byte boundary.
use codemirror_language::{StreamLanguage, StreamSettings};
use codemirror_legacy_modes::{
    LegacyMode,
    legacy_modes::{
        LegacyClikeCallbacks, LegacyClikeConfig, LegacyClikeHookResult as Hook, LegacyClikeState,
        LegacyPythonConfig, LegacyUnitDocument, clike, mk_python, try_mk_python,
    },
};
use codemirror_state::{Change, ChangeSet, Text, utf16};
use codemirror_stream_parser::{StreamParser, TokenizeError, utf16::StringStream};
use regex::Regex;
use serde_json::Value;
use std::sync::Arc;
mod support;
#[path = "support/units.rs"]
mod units;

fn fixture(name: &str) -> Value {
    include_str!("fixtures/legacy_edit_matrix.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .find(|r| r["promotionGate"] == name)
        .unwrap()
}
fn settings() -> StreamSettings {
    StreamSettings {
        tab_size: 8.try_into().unwrap(),
        indent_unit: 3,
    }
}
fn text(s: &str) -> utf16::Text {
    utf16::Text::from_units(&s.encode_utf16().collect::<Vec<_>>()).unwrap()
}
fn edit(row: &Value) -> (&str, &str, &str) {
    (
        row["source"].as_str().unwrap(),
        row["remove"].as_str().unwrap(),
        row["insert"].as_str().unwrap(),
    )
}
fn check_bytes(row: &Value, language: &StreamLanguage<impl StreamParser>) {
    let (source, old, new) = edit(row);
    let at = source.find(old).unwrap();
    let mut doc = language.parse(Text::new(source), settings()).unwrap();
    assert_eq!(support::snapshot(&doc), row["before"]);
    for (old, new, stage) in [(old, new, "after"), (new, old, "before")] {
        doc.apply_changes(&ChangeSet::single(Change::new(at..at + old.len(), new)).unwrap())
            .unwrap();
        assert_eq!(support::snapshot(&doc), row[stage]);
    }
}
fn check_units<M: StreamParser>(row: &Value, mut doc: LegacyUnitDocument<M>) {
    let (source, old, new) = edit(row);
    let at = source[..source.find(old).unwrap()].encode_utf16().count();
    assert_eq!(units::snapshot(&doc), row["before"]);
    assert_eq!(units::raw(&doc), row["raw"][0]);
    for (old, new, stage, i) in [(old, new, "after", 1), (new, old, "before", 0)] {
        doc.apply_changes(
            &utf16::ChangeSet::of(
                doc.text().len(),
                [utf16::Change::new(
                    at..at + old.encode_utf16().count(),
                    text(new),
                )],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(units::snapshot(&doc), row[stage]);
        assert_eq!(units::raw(&doc), row["raw"][i]);
    }
}

#[test]
fn clike_callback_consumes_one_original_unit() {
    #[derive(Debug)]
    struct OneUnit;
    impl LegacyClikeCallbacks for OneUnit {
        fn token(
            &self,
            s: &mut StringStream<'_>,
            st: &mut LegacyClikeState,
            _: Option<&str>,
        ) -> Hook {
            if s.current() == [120] {
                s.next();
                Hook::Style("atom")
            } else if st.prev_token.as_deref() == Some("atom") {
                assert_eq!(s.current(), [0xddea]);
                Hook::Style("number")
            } else {
                Hook::Continue
            }
        }
    }
    let mode = clike(LegacyClikeConfig {
        is_identifier_char: Some(Regex::new("[a-z]").unwrap()),
        callbacks: Some(Arc::new(OneUnit)),
        ..Default::default()
    });
    let row = fixture("clike-unit-hook");
    let (source, old, new) = edit(&row);
    check_units(&row, mode.parse_utf16(text(source), settings()).unwrap());
    let edited = Text::new(source.replace(old, new));
    let rendered = mode.render(&edited, settings()).unwrap();
    assert_eq!(
        rendered
            .iter()
            .map(|s| (s.units.clone(), s.bytes.clone()))
            .collect::<Vec<_>>(),
        [(0..4, Some(0..4)), (6..8, None), (8..9, None)]
    );
    assert!(matches!(
        mode.language().parse(edited, settings()),
        Err(TokenizeError::NoProgress { position: 6 })
    ));
}
#[test]
fn matching_half_styles_publish_one_byte_span_without_losing_callback_state() {
    #[derive(Debug)]
    struct Joined;
    impl LegacyClikeCallbacks for Joined {
        fn token(
            &self,
            s: &mut StringStream<'_>,
            st: &mut LegacyClikeState,
            _: Option<&str>,
        ) -> Hook {
            match s.current() {
                [120] => Hook::Style(if s.next() == Some(&[0xd83e][..]) {
                    "atom"
                } else {
                    "number"
                }),
                [0xddea] if st.prev_token.as_deref() == Some("atom") => Hook::Style("atom"),
                [121] => Hook::Style(if st.prev_token.as_deref() == Some("atom") {
                    "keyword"
                } else {
                    "string"
                }),
                _ => Hook::Continue,
            }
        }
    }
    let mode = clike(LegacyClikeConfig {
        is_identifier_char: Some(Regex::new("[a-z]").unwrap()),
        callbacks: Some(Arc::new(Joined)),
        ..Default::default()
    });
    let row = fixture("clike-joined-hook");
    check_bytes(&row, &mode.language());
    check_units(
        &row,
        mode.parse_utf16(text(edit(&row).0), settings()).unwrap(),
    );
}
#[test]
fn python_extra_keyword_is_a_pattern_fragment() {
    for (name, keyword, builtins) in [
        ("python-word-regexp", "do+", vec![]),
        (
            "python-word-groups",
            r"(go)\30",
            vec!["f(?=oo)".into(), "n[0-9]+".into()],
        ),
        ("python-word-units", r"a\uD83E\uDDEA(?=x)", vec![]),
    ] {
        let row = fixture(name);
        let mode = mk_python(LegacyPythonConfig {
            extra_keywords: vec![keyword.into()],
            extra_builtins: builtins,
            ..Default::default()
        });
        check_bytes(&row, &mode.language());
        check_units(
            &row,
            mode.parse_utf16(text(edit(&row).0), settings()).unwrap(),
        );
    }
    assert!(
        try_mk_python(LegacyPythonConfig {
            extra_keywords: vec!["[".into()],
            ..Default::default()
        })
        .is_err()
    );
    let empty = mk_python(LegacyPythonConfig {
        extra_keywords: vec![String::new()],
        ..Default::default()
    });
    assert!(matches!(
        empty.language().parse(Text::new("x"), settings()),
        Err(TokenizeError::NoProgress { position: 0 })
    ));
}
#[test]
fn pug_ninth_escape_is_still_a_valid_function_body() {
    let row = fixture("pug-label-limit");
    check_bytes(&row, LegacyMode::Pug.language());
    check_units(
        &row,
        LegacyMode::Pug
            .parse_utf16(text(edit(&row).0), settings())
            .unwrap(),
    );
}
