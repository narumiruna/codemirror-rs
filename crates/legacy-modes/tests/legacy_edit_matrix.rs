//! Replay editor queries in UTF-16 coordinates from the SRI-verified stream modes.

use codemirror_language::{StreamLanguage, StreamSettings};
use codemirror_legacy_modes::{
    LegacyMode,
    legacy_modes::{
        LegacyClikeConfig, LegacyClikeWords, LegacyCssConfig, LegacyCssKeywordOverrides,
        LegacyExport, LegacyFactory, LegacyPythonConfig, LegacySqlConfig, LegacyXmlConfig,
        asn1::{Asn1Config, asn1},
        clike, mk_css, mk_python, mk_xml,
        simple_mode::{SimpleRule, SimpleToken, SimpleTokenValue, simple_mode},
        sql,
    },
};
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::{StreamParser, StringStream, read_token};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/legacy_edit_matrix.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

mod support;
use support::snapshot;

fn replay(language: &StreamLanguage<impl StreamParser>, row: &Value, label: &str) {
    let source = row["source"].as_str().unwrap();
    let remove = row["remove"].as_str().unwrap();
    let insert = row["insert"].as_str().unwrap();
    let at = source.find(remove).unwrap();
    let settings = StreamSettings {
        tab_size: 8.try_into().unwrap(),
        indent_unit: 3,
    };
    let mut doc = language.parse(Text::new(source), settings).unwrap();
    assert_eq!(snapshot(&doc), row["before"], "{label}: before");
    for (old, new, stage) in [(remove, insert, "after"), (insert, remove, "before")] {
        doc.apply_changes(&ChangeSet::single(Change::new(at..at + old.len(), new)).unwrap())
            .unwrap();
        assert_eq!(
            snapshot(&doc),
            row[stage],
            "{label}: replace {old:?} with {new:?}"
        );
    }
}

fn bundled(row: &Value) -> LegacyMode {
    let module = row["module"].as_str().unwrap();
    LegacyMode::from_export(
        &format!("@codemirror/legacy-modes/mode/{module}"),
        row["name"].as_str().unwrap(),
    )
    .unwrap()
}

#[test]
fn public_namespace_matches_the_pinned_modules() {
    const PREFIX: &str = "@codemirror/legacy-modes/mode/";
    let mut checked = 0;
    for row in cases() {
        let (path, name, expected) = if let Some(path) = row["module"].as_str() {
            (
                path,
                row["name"].as_str().unwrap(),
                LegacyExport::Mode(bundled(&row)),
            )
        } else if let Some(path) = row["factoryModule"].as_str() {
            let name = row["factory"].as_str().unwrap();
            let factory = match name {
                "asn1" => LegacyFactory::Asn1,
                "clike" => LegacyFactory::Clike,
                "mkCSS" => LegacyFactory::Css,
                "mkPython" => LegacyFactory::Python,
                "simpleMode" => LegacyFactory::SimpleMode,
                "sql" => LegacyFactory::Sql,
                "mkXML" => LegacyFactory::Xml,
                _ => panic!("unexpected factory {name}"),
            };
            (path, name, LegacyExport::Factory(factory))
        } else {
            continue;
        };
        assert_eq!(
            LegacyExport::from_export(&format!("{PREFIX}{path}"), name),
            Some(expected)
        );
        assert_eq!(LegacyExport::from_export(path, name), None);
        assert_eq!(
            LegacyExport::from_export(&format!("{PREFIX}{path}.js"), name),
            None
        );
        checked += 1;
    }
    assert_eq!(checked, 151);
    let Some(LegacyExport::Keywords(table)) =
        LegacyExport::from_export(&format!("{PREFIX}css"), "keywords")
    else {
        panic!("missing keyword table")
    };
    // The capture script also checks every array against the full pinned table
    // used by the cross-crate legacy_style_modes test.
    let expected: Value = serde_json::from_str(include_str!(
        "../../parity-tests/tests/fixtures/legacy_style_keywords.json"
    ))
    .unwrap();
    for (key, values) in [
        ("properties", table.properties),
        ("colors", table.colors),
        ("fonts", table.fonts),
        ("values", table.values),
        ("all", table.all),
    ] {
        assert_eq!(json!(values), expected[key], "{key}");
    }
    assert_eq!(
        LegacyExport::from_export(&format!("{PREFIX}sql"), "keywords"),
        None
    );
}

#[test]
fn stream_edit_and_revert_match_all_concrete_exports() {
    let mut seen = Vec::new();
    for row in cases().filter(|row| row["module"].is_string()) {
        let name = row["name"].as_str().unwrap();
        let mode = bundled(&row);
        assert!(!seen.contains(&mode));
        seen.push(mode);
        replay(mode.language(), &row, name);
    }
    assert_eq!(seen.len(), LegacyMode::ALL.len());
}

fn raw_lines<M: StreamParser>(
    mode: &M,
    state: &mut M::State,
    source: &str,
    mut offset: usize,
) -> Vec<Value> {
    let mut rows = Vec::new();
    for line in source.split('\n') {
        let mut stream = StringStream::new(line, 8.try_into().unwrap(), 3);
        if line.is_empty() {
            mode.blank_line(state, 3);
        }
        while !stream.eol() {
            let token = read_token(mode, state, 0, &mut stream).unwrap();
            let pos = |at| offset + line[..at].encode_utf16().count();
            rows.push(json!([
                pos(token.range.start),
                pos(token.range.end),
                token.style
            ]));
        }
        offset += line.encode_utf16().count() + 1;
    }
    rows
}

#[test]
fn raw_token_cursor_positions_from_copied_state_match_at_scalar_boundaries() {
    let mut diffs = Vec::new();
    for row in cases().filter(|row| row["module"].is_string()) {
        let name = row["name"].as_str().unwrap();
        let mode = bundled(&row);
        let before = row["source"].as_str().unwrap();
        let after = before.replacen(
            row["remove"].as_str().unwrap(),
            row["insert"].as_str().unwrap(),
            1,
        );
        // Save the state after the line containing the block comment opener.
        // Scan different continuations without consuming that checkpoint.
        let at = before.find(row["remove"].as_str().unwrap()).unwrap();
        let prefix = before[..at].strip_suffix('\n').unwrap();
        let mut checkpoint = mode.start_state(3);
        let initial = raw_lines(&mode, &mut checkpoint, prefix, 0);
        let offset = before[..at].encode_utf16().count();
        for (stage, source) in [(0, before), (1, after.as_str()), (0, before)] {
            let units: Vec<_> = source.encode_utf16().collect();
            let mut expected: Vec<Value> = Vec::new();
            for span in row["raw"][stage].as_array().unwrap() {
                let start = span[0].as_u64().unwrap() as usize;
                // Native byte streams cannot stop between surrogate halves. Join
                // just that boundary and require the pin to give both halves the same style.
                if (0xdc00..=0xdfff).contains(&units[start]) {
                    let prev = expected.last_mut().unwrap();
                    assert_eq!(prev[1], span[0]);
                    assert_eq!(prev[2], span[2], "{name}");
                    prev[1] = span[1].clone();
                } else {
                    expected.push(span.clone());
                }
            }
            let mut actual = initial.clone();
            actual.extend(raw_lines(
                &mode,
                &mut mode.copy_state(&checkpoint),
                &source[at..],
                offset,
            ));
            if actual != expected {
                diffs.push(format!(
                    "{name}/{stage}: expected {}, got {}",
                    json!(expected),
                    json!(actual)
                ));
            }
        }
    }
    assert!(diffs.is_empty(), "\n{}", diffs.join("\n"));
}

#[test]
fn configured_factory_edits_match_all_seven_pins() {
    let mut seen = std::collections::HashSet::new();
    for row in cases().filter(|row| row["factory"].is_string()) {
        let factory = row["factory"].as_str().unwrap();
        assert!(seen.insert(factory.to_owned()));
        match factory {
            "asn1" => replay(
                &StreamLanguage::new(asn1(Asn1Config {
                    keywords: Some(["first".into(), "βfirst".into(), "🧪first".into()].into()),
                    ..Default::default()
                })),
                &row,
                factory,
            ),
            "clike" => replay(
                &clike(LegacyClikeConfig {
                    keywords: LegacyClikeWords::List(vec!["first".into()]),
                    ..Default::default()
                })
                .language(),
                &row,
                factory,
            ),
            "mkCSS" => replay(
                &mk_css(LegacyCssConfig {
                    inline: true,
                    keywords: LegacyCssKeywordOverrides {
                        property_keywords: Some(["first".into()].into()),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .language(),
                &row,
                factory,
            ),
            "mkPython" => replay(
                &mk_python(LegacyPythonConfig {
                    extra_keywords: vec!["first".into()],
                    hanging_indent: Some(5),
                    ..Default::default()
                })
                .language(),
                &row,
                factory,
            ),
            "sql" => replay(
                &sql(LegacySqlConfig {
                    keywords: "first".into(),
                    ..Default::default()
                })
                .language(),
                &row,
                factory,
            ),
            "mkXML" => replay(
                &mk_xml(LegacyXmlConfig {
                    allow_missing: Some(true),
                    multiline_tag_indent_factor: 2,
                    multiline_tag_indent_past_tag: false,
                    ..Default::default()
                })
                .language(),
                &row,
                factory,
            ),
            "simpleMode" => {
                let rules = vec![
                    SimpleRule {
                        token: SimpleToken::Style("atom".into()),
                        indent: true,
                        ..SimpleRule::new("first")
                    },
                    SimpleRule {
                        token: SimpleToken::Style("keyword".into()),
                        dedent: true,
                        ..SimpleRule::new("end")
                    },
                ];
                replay(
                    &simple_mode([("start", rules)], Default::default())
                        .unwrap()
                        .into_language(),
                    &row,
                    factory,
                );
            }
            _ => panic!("unexpected factory {factory}"),
        }
    }
    assert_eq!(seen.len(), 7);
}

#[test]
fn simple_mode_uses_the_streams_ecmascript_patterns() {
    let row = cases()
        .find(|r| r["factoryCase"] == "simple-mode-patterns")
        .unwrap();
    let styled = |source: &str, style: &str| SimpleRule {
        token: SimpleToken::Style(style.into()),
        ..SimpleRule::new(source)
    };
    let rules = vec![
        styled(r"\x!", "atom"),
        SimpleRule {
            unicode: true,
            ignore_case: true,
            ..styled(r"\w\b", "keyword")
        },
        styled(r"(?:(?<unit>β)|(?<unit>🧪))\k<unit>", "number"),
    ];
    replay(
        &simple_mode([("start", rules)], Default::default())
            .unwrap()
            .into_language(),
        &row,
        "ECMAScript pattern semantics",
    );
}

#[test]
fn simple_mode_callback_can_observe_both_halves_of_a_capture() {
    let rules = vec![
        SimpleRule {
            token: SimpleToken::Callback(Box::new(|m| {
                let high = m.named_utf16("head").unwrap();
                SimpleTokenValue::Style(
                    if high.as_ref() == [0xd83e] {
                        "atom"
                    } else {
                        "number"
                    }
                    .into(),
                )
            })),
            ..SimpleRule::new(r"(?=(?<head>.))..!")
        },
        SimpleRule {
            token: SimpleToken::Callback(Box::new(|m| {
                let low = m.get_utf16(1).unwrap();
                assert_eq!(m.get(1), None);
                SimpleTokenValue::Style(
                    if low.as_ref() == [0xddea] {
                        "keyword"
                    } else {
                        "string"
                    }
                    .into(),
                )
            })),
            ..SimpleRule::new(r".?(?<tail>.)\?")
        },
    ];
    let row = cases()
        .find(|row| row["factoryCase"] == "capture-units")
        .unwrap();
    replay(
        &simple_mode([("start", rules)], Default::default())
            .unwrap()
            .into_language(),
        &row,
        "callback unit captures",
    );
}

#[test]
fn configured_hooks_observe_stream_input_across_edits() {
    use codemirror_legacy_modes::legacy_modes::{
        LegacyClikeHookResult as C, LegacySqlHookResult as S,
    };
    for name in ["clike-hooks", "css-hook", "sql-hook"] {
        let row = cases().find(|r| r["factoryCase"] == name).unwrap();
        match name {
            "clike-hooks" => replay(
                &clike(LegacyClikeConfig {
                    keywords: LegacyClikeWords::Predicate(|w| w == "🧪x"),
                    is_reserved_identifier: Some(|w| w == "__r"),
                    hooks: vec![('@', |s| {
                        s.eat('!');
                        C::Continue
                    })],
                    token_hook: Some(|s, style| {
                        if s.current() == "@!abc" && style == Some("variable") {
                            C::Style("atom")
                        } else {
                            C::Continue
                        }
                    }),
                    indent_hook: Some(|ctx, after, unit| {
                        (after == "__r").then_some(unit + ctx.column)
                    }),
                    ..Default::default()
                })
                .language(),
                &row,
                name,
            ),
            "css-hook" => replay(
                &mk_css(LegacyCssConfig {
                    inline: true,
                    token_hooks: Some(
                        [(
                            '%',
                            (|s: &mut StringStream<'_>| {
                                s.eat('!');
                                None
                            })
                                as codemirror_legacy_modes::legacy_modes::LegacyCssTokenHook,
                        )]
                        .into(),
                    ),
                    ..Default::default()
                })
                .language(),
                &row,
                name,
            ),
            _ => replay(
                &sql(LegacySqlConfig {
                    hooks: vec![('@', |s| {
                        if s.match_str("🧪", true, false) {
                            S::Style("atom")
                        } else {
                            S::Continue
                        }
                    })],
                    ..Default::default()
                })
                .language(),
                &row,
                name,
            ),
        }
    }
}

#[test]
fn css_and_sql_hooks_resume_with_their_delimiter_context() {
    use codemirror_legacy_modes::legacy_modes::{
        LegacyCssHookToken as CssToken, LegacyCssParserState, LegacyCssPhase, LegacyCssStateHook,
        LegacyCssTokenKind as Kind, LegacySqlHookResult as SqlResult, LegacySqlState,
    };
    fn css_tail(s: &mut StringStream<'_>, st: &mut LegacyCssParserState) -> CssToken {
        s.skip_to_end();
        let token = CssToken::new(
            Kind::Comment,
            Some(if st.user_data == true {
                "string"
            } else {
                "number"
            }),
        );
        if s.current() == "stop" {
            token
        } else {
            token.with_state_continuation(css_tail)
        }
    }
    fn css_open(s: &mut StringStream<'_>, st: &mut LegacyCssParserState) -> Option<CssToken> {
        s.skip_to_end();
        let in_value = st.contexts().last().unwrap().phase == LegacyCssPhase::Property;
        st.user_data = json!(in_value);
        Some(
            CssToken::new(
                Kind::Comment,
                Some(if in_value { "atom" } else { "keyword" }),
            )
            .with_state_continuation(css_tail),
        )
    }
    fn sql_open(s: &mut StringStream<'_>, st: &mut LegacySqlState) -> SqlResult {
        s.skip_to_end();
        let paren = st.contexts().last().is_some_and(|c| c.closing == ")");
        st.user_data = json!(paren);
        st.set_tokenizer(Some(|s, st| {
            s.skip_to_end();
            if s.current() == "stop" {
                st.set_tokenizer(None);
            }
            Some(if st.user_data == true {
                "string"
            } else {
                "number"
            })
        }));
        SqlResult::Style(if paren { "atom" } else { "keyword" })
    }
    let css = mk_css(Default::default())
        .with_state_hooks([('%', css_open as LegacyCssStateHook)].into())
        .language();
    let sql = sql(Default::default())
        .with_state_hooks(vec![('@', sql_open)])
        .language();
    for name in ["css-state", "sql-state", "css-resume", "sql-resume"] {
        let row = cases().find(|r| r["factoryCase"] == name).unwrap();
        if name.starts_with("css") {
            replay(&css, &row, name);
        } else {
            replay(&sql, &row, name);
        }
    }
}

#[test]
fn clike_post_token_observes_the_previous_line() {
    use codemirror_legacy_modes::legacy_modes::{
        LegacyClikeCallbacks, LegacyClikeHookResult, LegacyClikeState,
    };
    #[derive(Debug)]
    struct Previous;
    impl LegacyClikeCallbacks for Previous {
        fn token(
            &self,
            s: &mut codemirror_stream_parser::utf16::StringStream<'_>,
            state: &mut LegacyClikeState,
            _: Option<&str>,
        ) -> LegacyClikeHookResult {
            if s.current() == [120] {
                LegacyClikeHookResult::Style(if state.prev_token.as_deref() == Some("keyword") {
                    "atom"
                } else {
                    "number"
                })
            } else {
                LegacyClikeHookResult::Continue
            }
        }
    }
    let row = cases()
        .find(|r| r["factoryCase"] == "clike-state-hook")
        .unwrap();
    replay(
        &clike(LegacyClikeConfig {
            keywords: LegacyClikeWords::List(vec!["key".into()]),
            callbacks: Some(std::sync::Arc::new(Previous)),
            ..Default::default()
        })
        .language(),
        &row,
        "previous-line style",
    );
}

#[test]
fn configured_byte_render_reports_unrepresentable_spans_without_losing_callback_input() {
    let mode = simple_mode(
        [
            (
                "start",
                vec![SimpleRule {
                    token: SimpleToken::Style("string".into()),
                    push: Some("tail".into()),
                    ..SimpleRule::new(r"\ud83e")
                }],
            ),
            (
                "tail",
                vec![SimpleRule {
                    token: SimpleToken::Callback(Box::new(|m| {
                        assert!(m.try_input().is_none());
                        let low = m.named_utf16("low").unwrap();
                        let style = if m.input_utf16()[0] == 0xddea && m.get_utf16(0) == Some(low) {
                            "atom"
                        } else {
                            "number"
                        };
                        SimpleTokenValue::Style(style.into())
                    })),
                    next: Some("next".into()),
                    ..SimpleRule::new("(?<low>.)")
                }],
            ),
            (
                "next",
                vec![SimpleRule {
                    token: SimpleToken::Style("keyword".into()),
                    pop: true,
                    ..SimpleRule::new("x")
                }],
            ),
        ],
        Default::default(),
    )
    .unwrap();
    let row = cases()
        .find(|r| r["factoryCase"] == "split-render")
        .unwrap();
    let mut editor = codemirror_state::EditorState::new(row["source"].as_str().unwrap());
    let language = mode.clone().into_language();
    let mut byte_doc = language
        .parse(editor.text().clone(), Default::default())
        .unwrap();
    for (stage, old, new) in [
        ("before", "β", "🧪"),
        ("after", "🧪", "β"),
        ("before", "β", "β"),
    ] {
        let text = editor.text();
        let spans = mode.render(text, Default::default()).unwrap();
        let expected = &row[stage]["spans"];
        assert_eq!(
            json!(
                spans
                    .iter()
                    .map(|s| json!([
                        s.units.start,
                        s.units.end,
                        s.tags.iter().map(|t| t.name()).collect::<Vec<_>>()
                    ]))
                    .collect::<Vec<_>>()
            ),
            *expected
        );
        if stage == "after" {
            assert_eq!(text.as_str(), "🧪x\nx");
            assert!(spans[0].bytes.is_none() && spans[1].bytes.is_none());
            assert_eq!(text.slice(spans[2].bytes.clone().unwrap()), Some("x"));
        }
        let changes = ChangeSet::single(Change::new(0..old.len(), new)).unwrap();
        if new == "🧪" {
            assert!(matches!(
                byte_doc.apply_changes(&changes),
                Err(codemirror_language::StreamUpdateError::Tokenize(
                    codemirror_stream_parser::TokenizeError::NoProgress { position: 0 }
                ))
            ));
            assert_eq!(byte_doc.text(), text);
        }
        editor
            .update(codemirror_state::Transaction::new(changes))
            .unwrap();
    }
}

#[test]
fn signed_indent_is_preserved_until_applied_to_an_editor_column() {
    let mut count = 0;
    for row in cases().filter(|r| r["signedMode"].is_array() || r["signedAudit"].is_array()) {
        let id = row.get("signedMode").unwrap_or(&row["signedAudit"]);
        let mode = LegacyMode::from_export(
            &format!("@codemirror/legacy-modes/mode/{}", id[0].as_str().unwrap()),
            id[1].as_str().unwrap(),
        )
        .unwrap();
        let settings = StreamSettings {
            tab_size: 8.try_into().unwrap(),
            indent_unit: 3,
        };
        let source = row["source"].as_str().unwrap();
        let mut doc = mode.language().parse(Text::new(source), settings).unwrap();
        let old = row["remove"].as_str().unwrap();
        let at = source.find(old).unwrap();
        for (stage, remove, insert) in [
            ("before", old, "x"),
            ("after", "x", old),
            ("before", old, old),
        ] {
            let signed = doc
                .indentation_signed(at, Default::default())
                .unwrap()
                .unwrap();
            assert_eq!(json!(signed), row[stage]["indents"][1], "{mode:?} {stage}");
            assert_eq!(doc.indentation(at, Default::default()).unwrap(), Some(0));
            doc.apply_changes(
                &ChangeSet::single(Change::new(at..at + remove.len(), insert)).unwrap(),
            )
            .unwrap();
        }
        count += 1;
    }
    assert_eq!(count, 13);
    let row = cases()
        .find(|r| r["factoryCase"] == "python-root-indent")
        .unwrap();
    replay(
        &mk_python(LegacyPythonConfig {
            hanging_indent: Some(5),
            ..Default::default()
        })
        .language(),
        &row,
        "configured Python root dedent",
    );
}

#[test]
fn simple_mode_half_transition() {
    let row = cases()
        .find(|r| r["factoryCase"] == "simple-mode-half-transition")
        .unwrap();
    let rules = [
        (
            "start",
            vec![SimpleRule {
                next: Some("low".into()),
                ..SimpleRule::new(r"\ud83e")
            }],
        ),
        (
            "low",
            vec![SimpleRule {
                next: Some("done".into()),
                ..SimpleRule::new(r"\uddea")
            }],
        ),
        (
            "done",
            vec![SimpleRule {
                token: SimpleToken::Style("keyword".into()),
                ..SimpleRule::new("x")
            }],
        ),
    ];
    replay(
        &simple_mode(rules, Default::default())
            .unwrap()
            .into_language(),
        &row,
        "low surrogate transition",
    );
}

#[test]
fn pug_attribute_boundaries_match_pin_after_expression_edits() {
    for row in cases().filter(|row| row["pug"].is_string()) {
        replay(
            LegacyMode::Pug.language(),
            &row,
            row["pug"].as_str().unwrap(),
        );
    }
}
