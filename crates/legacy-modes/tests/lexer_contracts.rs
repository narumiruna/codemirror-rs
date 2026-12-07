use codemirror_legacy_modes::legacy_modes::{
    LegacyClikeConfig, LegacyClikePatterns, LegacyPattern, LegacyPythonPatterns, clike, mk_python,
    simple_mode::{SimpleRule, SimpleToken, simple_mode},
};
use codemirror_stream_parser::{
    StreamParser, StringStream, TokenizeError, read_token,
    utf16::{RegExp, scanner_line::ScannerLine},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/lexer_contracts.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
}

fn replay<M: StreamParser>(row: &Value, mode: M, patterns: &[LegacyPattern]) {
    let mut state = mode.start_state(2);
    let indices = || {
        patterns
            .iter()
            .map(|p| p.lock().unwrap().last_index)
            .collect::<Vec<_>>()
    };
    let mut trace = vec![];
    for units in row["lines"].as_array().unwrap() {
        let line = ScannerLine::new(serde_json::from_value(units.clone()).unwrap());
        trace.push(json!([
            "indent",
            mode.indent_signed(&state, line.text().trim_start(), 2),
            indices()
        ]));
        let mut s = line.stream(4.try_into().unwrap(), 2);
        let mut stalls = 0;
        while !s.eol() && stalls < 10 {
            s.start_token();
            let style = mode.token(&mut s, &mut state);
            trace.push(json!([
                line.unit(s.start()),
                line.unit(s.pos()),
                style,
                indices()
            ]));
            stalls = if s.start() == s.pos() { stalls + 1 } else { 0 };
        }
    }
    assert_eq!(json!(trace), row["trace"], "{}", row["name"]);
}
#[test]
fn configured_factories_match_unit_cursors_and_every_last_index() {
    for row in rows().filter(|r| r["factory"].is_string()) {
        let patterns: Vec<_> = row["patterns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                Arc::new(Mutex::new(
                    RegExp::new(p[0].as_str().unwrap(), p[1].as_str().unwrap()).unwrap(),
                ))
            })
            .collect();
        let get = |name: &str| {
            row["slots"][name]
                .as_u64()
                .map(|i| patterns[i as usize].clone())
        };
        if row["factory"] == "python" {
            let mode = mk_python(Default::default()).with_patterns(LegacyPythonPatterns {
                identifiers: get("identifiers"),
                operators: get("operators"),
                single_operators: get("singleOperators"),
                double_operators: get("doubleOperators"),
                double_delimiters: get("doubleDelimiters"),
                triple_delimiters: get("tripleDelimiters"),
                delimiters: get("delimiters"),
                single_delimiters: get("singleDelimiters"),
            });
            replay(&row, mode, &patterns);
        } else {
            let mode = clike(LegacyClikeConfig {
                patterns: Some(Arc::new(LegacyClikePatterns {
                    number_start: get("numberStart"),
                    number: get("number"),
                    is_punctuation_char: get("isPunctuationChar"),
                    is_operator_char: get("isOperatorChar"),
                    is_identifier_char: get("isIdentifierChar"),
                    dont_indent_statements: get("dontIndentStatements"),
                })),
                ..Default::default()
            });
            replay(&row, mode, &patterns);
        }
    }
}
#[test]
fn copies_share_pending_groups_not_the_active_state_or_indent_stack() {
    let mode = simple_mode(
        [
            (
                "start",
                vec![SimpleRule {
                    token: SimpleToken::Groups(
                        ["keyword", "number", "atom"].map(|s| Some(s.into())).into(),
                    ),
                    push: Some("body".into()),
                    indent: true,
                    ..SimpleRule::new("(a)(b)(cc)")
                }],
            ),
            (
                "body",
                vec![SimpleRule {
                    token: SimpleToken::Style("operator".into()),
                    pop: true,
                    dedent: true,
                    ..SimpleRule::new("!")
                }],
            ),
        ],
        Default::default(),
    )
    .unwrap();
    let stream = || StringStream::new("abcc!", 4.try_into().unwrap(), 2);
    let mut a = stream();
    let mut state = mode.start_state(2);
    let step = |s: &mut StringStream<'_>, st: &mut _| match read_token(&mode, st, 0, s) {
        Ok(t) => json!([t.range.start, t.range.end, t.style, mode.indent(st, "", 2)]),
        Err(TokenizeError::NoProgress { position }) => json!(["error", position]),
        Err(e) => panic!("{e}"),
    };
    let mut trace = vec![step(&mut a, &mut state)];
    let mut other = stream();
    other.set_pos(a.pos()).unwrap();
    let mut fork = mode.copy_state(&state);
    for (s, st) in [(&mut other, &mut fork), (&mut a, &mut state)] {
        trace.push(step(s, st));
    }
    trace.push(step(&mut other, &mut fork));
    trace.push(step(&mut a, &mut state));
    assert_eq!(
        json!(trace),
        rows().find(|r| r["name"] == "pending").unwrap()["trace"]
    );
}
#[test]
fn empty_rules_run_actions_without_falling_through() {
    let mode = simple_mode(
        [(
            "start",
            vec![
                SimpleRule {
                    indent: true,
                    token: SimpleToken::Style("atom".into()),
                    ..SimpleRule::new("(?=x)")
                },
                SimpleRule {
                    token: SimpleToken::Style("keyword".into()),
                    ..SimpleRule::new("x")
                },
            ],
        )],
        Default::default(),
    )
    .unwrap();
    let mut s = StringStream::new("x", 4.try_into().unwrap(), 2);
    let mut state = mode.start_state(2);
    let attempts = (0..10)
        .map(|_| {
            json!([
                mode.token(&mut s, &mut state),
                s.pos(),
                mode.indent(&state, "", 2)
            ])
        })
        .collect::<Vec<_>>();
    assert_eq!(
        json!(attempts),
        rows().find(|r| r["name"] == "empty-rule").unwrap()["attempts"]
    );
    assert!(matches!(
        read_token(&mode, &mut state, 0, &mut s),
        Err(TokenizeError::NoProgress { position: 0 })
    ));
}
