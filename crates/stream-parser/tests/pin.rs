use codemirror_stream_parser::utf16::{RegExp, RegExpError, RegExpMatch, StringStream};
use serde_json::{Value, json};
use std::{collections::HashSet, num::NonZeroUsize};

const TAB: NonZeroUsize = NonZeroUsize::new(4).unwrap();

#[test]
fn complete_bmp_reference_pairs_preserve_captures_and_state() {
    let data: Value = serde_json::from_str(include_str!("fixtures/reference_pairs.json")).unwrap();
    let pairs: Vec<u32> = serde_json::from_value(data["pairs"].clone()).unwrap();
    for variant in data["variants"].as_array().unwrap() {
        let flags = variant["flags"].as_str().unwrap();
        let mut re = RegExp::new(r"^(?<pair>.!):(?i:\k<pair>)$", flags).unwrap();
        let xor: HashSet<u16> = serde_json::from_value(variant["xor"].clone()).unwrap();
        let identity: HashSet<u16> = serde_json::from_value(variant["identity"].clone()).unwrap();
        let rejected: HashSet<u32> = serde_json::from_value(variant["rejected"].clone()).unwrap();
        let mut check = |a, b, yes| {
            re.last_index = 0;
            let line = [a, 33, 58, b, 33];
            let mut stream = StringStream::new(&line, TAB, 2);
            let result = stream.try_match_regex(&mut re, true).unwrap();
            assert_eq!(result.is_some(), yes, "{flags}: {a:04x}, {b:04x}");
            if let Some(RegExpMatch::Single(m)) = result {
                assert_eq!(m.input(), line);
                assert_eq!(m.index(), 0);
                assert!(m.indices().unwrap().eq([Some(0..5), Some(0..2)]));
                assert!(m.named_indices().unwrap().eq([("pair", Some(0..2))]));
                assert!(m.captures().eq([Some(&line[..]), Some(&line[..2])]));
                assert!(m.named_captures().eq([("pair", Some(&line[..2]))]));
            }
            assert_eq!(
                (stream.pos, re.last_index),
                if yes { (5, 5) } else { (0, 0) }
            );
        };
        for u in 0..=u16::MAX {
            check(u, u, !identity.contains(&u));
            check(u, u ^ 32, xor.contains(&u));
        }
        for &id in &pairs {
            check((id >> 16) as u16, id as u16, !rejected.contains(&id));
        }
    }
}

#[test]
fn complex_string_and_property_set_matches_every_code_point() {
    let pin: Value = serde_json::from_str(include_str!("fixtures/set_membership.json")).unwrap();
    let bounds: Vec<u32> = serde_json::from_value(pin["bounds"].clone()).unwrap();
    let mut re = RegExp::new(
        pin["expression"].as_str().unwrap(),
        pin["flags"].as_str().unwrap(),
    )
    .unwrap();
    for cp in 0..=0x10ffff {
        let mut buf = [0; 2];
        let c: &[u16] = if let Some(ch) = char::from_u32(cp) {
            ch.encode_utf16(&mut buf)
        } else {
            buf[0] = cp as u16;
            &buf[..1]
        };
        let mut line = vec![35];
        line.extend_from_slice(c);
        line.push(58);
        line.extend_from_slice(c);
        let mut s = StringStream::new(&line, TAB, 2);
        s.pos = 1;
        s.start_token();
        re.last_index = 0;
        let result = s.try_match_regex(&mut re, true).unwrap();
        let yes = bounds.partition_point(|&v| v <= cp) % 2 != 0;
        assert_eq!(result.is_some(), yes, "U+{cp:04X}");
        if let Some(RegExpMatch::Single(m)) = result {
            assert_eq!(m.input(), &line[1..]);
            assert_eq!(m.index(), 0);
            assert!(
                m.indices()
                    .unwrap()
                    .eq([Some(0..line.len() - 1), Some(0..c.len())])
            );
            assert!(m.named_captures().eq([("c", Some(c))]));
        }
        assert_eq!(s.current(), if yes { &line[1..] } else { &[] });
        assert_eq!(s.pos, re.last_index + 1);
    }
}

#[test]
fn all_stream_methods_share_the_pins_mutable_cursor() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("fixtures/cursor.json")).unwrap();
    for case in cases {
        let line: Vec<u16> = serde_json::from_value(case["line"].clone()).unwrap();
        let steps = case["steps"].as_array().unwrap();
        let args: Vec<Vec<u16>> = steps
            .iter()
            .map(|s| serde_json::from_value(s[1].clone()).unwrap_or_default())
            .collect();
        let mut s = StringStream::new(&line, TAB, 2);
        if let Some(n) = case["override"].as_u64() {
            s = s.with_indentation_override(n as usize);
        }
        for (step, arg) in steps.iter().zip(&args) {
            let mut calls = vec![];
            let predicate = |ch| {
                calls.push(ch);
                (0xd800..=0xdfff).contains(&ch)
            };
            let number = || step[1].as_i64().unwrap() as isize;
            let result = match step[0].as_str().unwrap() {
                "eat" => json!(s.eat(arg)),
                "eatWhile" => json!(s.eat_while(arg)),
                "eatIf" => json!(s.eat_if(predicate)),
                "eatWhileIf" => json!(s.eat_while_if(predicate)),
                "eatSpace" => json!(s.eat_space()),
                "column" => json!(s.column()),
                "indentation" => json!(s.indentation()),
                "peek" => json!(s.peek()),
                "next" => json!(s.next()),
                "current" => json!(s.current()),
                "match" => json!(s.match_str(arg, true, true)),
                "skipTo" => json!(s.skip_to(arg)),
                "skipToEnd" => {
                    s.skip_to_end();
                    Value::Null
                }
                "string" => {
                    s.string = arg;
                    Value::Null
                }
                "start" => {
                    s.start = number();
                    Value::Null
                }
                "backUp" => {
                    s.back_up(number());
                    Value::Null
                }
                other => panic!("{other}"),
            };
            assert_eq!(
                step.as_array().unwrap()[2..],
                [
                    result,
                    json!(calls),
                    json!(s.pos),
                    json!(s.start),
                    json!(s.current()),
                    json!(s.eol()),
                    json!(s.sol())
                ],
                "{step}"
            );
        }
    }
}

#[test]
fn private_column_counter_and_whitespace_follow_the_pin() {
    let pin: Value = serde_json::from_str(include_str!("fixtures/columns.json")).unwrap();
    let spaces: HashSet<u16> = serde_json::from_value(pin["spaces"].clone()).unwrap();
    for n in 0..=u16::MAX {
        let line = [n];
        let mut s = StringStream::new(&line, TAB, 3);
        let yes = spaces.contains(&n);
        assert_eq!(s.eat_space(), yes, "U+{n:04x}");
        assert_eq!(s.pos, isize::from(yes));
        assert_eq!(s.indentation(), if n == 9 { 4 } else { usize::from(yes) });
    }
    type ColumnCase = (usize, Vec<u16>, Vec<(isize, usize, usize)>);
    let cases: Vec<ColumnCase> = serde_json::from_value(pin["columns"].clone()).unwrap();
    for (tab, line, values) in cases {
        let mut s = StringStream::new(&line, NonZeroUsize::new(tab).unwrap(), 3);
        for (start, col, indent) in values {
            if start == line.len() as isize + 8 {
                s.string = &[9];
            }
            s.start = start;
            s.pos = 1 - start;
            assert_eq!((s.column(), s.indentation()), (col, indent));
        }
    }
}

#[test]
fn declared_hooks_use_the_same_raw_stream_as_the_runtime_class() {
    use codemirror_stream_parser::utf16::StreamParser;
    struct Mode;
    impl StreamParser for Mode {
        type State = Vec<u16>;
        fn token(
            &self,
            stream: &mut StringStream<'_>,
            state: &mut Vec<u16>,
        ) -> Option<std::borrow::Cow<'_, [u16]>> {
            state.extend_from_slice(stream.next()?);
            None
        }
    }
    let mode = Mode;
    let mut stream = StringStream::new(&[0xd800], TAB, 2);
    let mut state = mode.start_state(2).unwrap_or_default();
    assert!(mode.token(&mut stream, &mut state).is_none());
    assert!(mode.copy_state(&state).is_none());
    let mut copy = state.clone();
    mode.blank_line(&mut copy, 2);
    copy.clear();
    assert_eq!(state, [0xd800]);
    assert!(mode.merge_tokens());
    assert_eq!(
        (
            mode.name(),
            mode.language_data(),
            mode.indent(&state, &[], 2)
        ),
        (None, None, None)
    );
}

#[test]
fn custom_hooks_share_state_without_a_clone_or_scalar_string_requirement() {
    use codemirror_stream_parser::utf16::StreamParser;
    use std::borrow::Cow;

    struct State {
        cols: usize,
        text: Vec<u16>,
    }
    struct Mode(Vec<u16>);
    impl StreamParser<Vec<u16>> for Mode {
        type State = State;
        fn name(&self) -> Option<&[u16]> {
            Some(&self.0)
        }
        fn language_data(&self) -> Option<&Vec<u16>> {
            Some(&self.0)
        }
        fn merge_tokens(&self) -> bool {
            false
        }
        fn start_state(&self, unit: usize) -> Option<State> {
            Some(State {
                cols: unit,
                text: vec![],
            })
        }
        fn token(&self, s: &mut StringStream<'_>, state: &mut State) -> Option<Cow<'_, [u16]>> {
            if state.cols == s.indent_unit {
                // Legal zero-width token that changes state.
                state.cols += 1;
                return None;
            }
            state.text.extend_from_slice(s.next()?);
            Some(Cow::Borrowed(&self.0))
        }
        fn blank_line(&self, state: &mut State, unit: usize) {
            state.cols += unit;
        }
        fn copy_state(&self, state: &State) -> Option<State> {
            Some(State {
                cols: state.cols,
                text: state.text.clone(),
            })
        }
        fn indent(&self, state: &State, after: &[u16], unit: usize) -> Option<isize> {
            (after == state.text).then_some(state.cols as isize - unit as isize)
        }
    }
    let m = Mode(vec![0xdc00]);
    let mut s = StringStream::new(&[0xd800], TAB, 4);
    let mut state = m.start_state(s.indent_unit).unwrap();
    assert_eq!(m.name(), Some(m.0.as_slice()));
    assert_eq!(m.language_data(), Some(&m.0));
    assert!(!m.merge_tokens());
    assert!(m.token(&mut s, &mut state).is_none());
    assert_eq!(s.pos, 0);
    assert_eq!(m.token(&mut s, &mut state).as_deref(), m.name());
    assert_eq!(s.current(), &[0xd800]);
    let mut copy = m.copy_state(&state).unwrap();
    m.blank_line(&mut copy, 3);
    assert_eq!(m.indent(&state, s.current(), 6), Some(-1));
    assert_eq!(m.indent(&copy, s.current(), 6), Some(2));
    assert_eq!(m.indent(&copy, &[0xdc00], 6), None);
}

#[test]
fn explicit_backing_width_survives_only_shared_slices() {
    let pin: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/backing_width.json")).unwrap();
    for row in pin {
        let line: Vec<u16> = serde_json::from_value(row[0].clone()).unwrap();
        let wide = row[1].as_bool().unwrap();
        let pos = row[2].as_i64().unwrap() as isize;
        let mut s = StringStream::new(&line, TAB, 2);
        let mut re = RegExp::new(r"(?<p>..):(?i:\1)", "duy").unwrap();
        let spans = |m: codemirror_stream_parser::utf16::RegExpCaptures<'_>| {
            m.indices()
                .unwrap()
                .map(|r| r.map(|r| [r.start, r.end]))
                .collect::<Vec<_>>()
        };
        s.pos = pos;
        let result = s
            .try_match_regex_with_width(&mut re, true, wide)
            .unwrap()
            .map(|m| {
                let RegExpMatch::Single(m) = m else {
                    unreachable!()
                };
                spans(m)
            });
        re.last_index = pos;
        let exec = re.try_exec_with_width(&line, wide).unwrap().map(spans);
        assert_eq!(
            [
                json!(result),
                json!(s.pos),
                json!(exec),
                json!(re.last_index)
            ],
            row.as_array().unwrap()[3..],
            "{row}"
        );
    }
}

#[test]
fn all_full_folds_replay_capture_based_replacements() {
    type Case = (Vec<u16>, Vec<Option<([usize; 2], [usize; 2], Vec<u16>)>>);
    let data: Value = serde_json::from_str(include_str!("fixtures/full_references.json")).unwrap();
    let variants: Vec<(String, String)> = serde_json::from_value(data["variants"].clone()).unwrap();
    let cases: Vec<Case> = serde_json::from_value(data["expanded"].clone()).unwrap();
    assert_eq!(cases.len(), 104);
    for (i, (source, flags)) in variants.iter().enumerate() {
        let mut re = RegExp::new(source, flags).unwrap();
        for (input, outputs) in &cases {
            let actual = re.try_exec(input).unwrap().map(|m| {
                let mut spans = m.indices().unwrap().map(|r| {
                    let r = r.unwrap();
                    [r.start, r.end]
                });
                let whole = spans.next().unwrap();
                let part = spans.next().unwrap();
                let p = m.named_captures().next().unwrap().1.unwrap();
                assert_eq!(p, &input[part[0]..part[1]]);
                let replacement =
                    [&input[..whole[0]], &[60], p, &[62], &input[whole[1]..]].concat();
                (whole, part, replacement)
            });
            assert_eq!(actual, outputs[i], "{source} /{flags}, {input:x?}");
        }
    }
}

#[test]
fn literal_casing_uses_the_pinned_unicode_version() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("fixtures/literal.json")).unwrap();
    for row in cases {
        let line: Vec<u16> = serde_json::from_value(row[0].clone()).unwrap();
        let pattern: Vec<u16> = serde_json::from_value(row[1].clone()).unwrap();
        let mut s = StringStream::new(&line, TAB, 2);
        s.pos = row[2].as_i64().unwrap() as isize;
        s.start_token();
        let result = s.match_str(&pattern, true, true);
        assert_eq!(
            [json!(result), json!(s.pos), json!(s.current())],
            row.as_array().unwrap()[3..],
            "{row}"
        );
    }
}

#[test]
fn folded_reference_preserves_original_offsets_and_capture_text() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/reference_disagreement.json")).unwrap();
    assert_eq!(pin["pin"]["indices"], json!([[0, 7], [0, 3]]));
    assert_eq!(pin["pos"], 7);
    assert_eq!(pin["last"], 7);
    let units: Vec<u16> = serde_json::from_value(pin["input"].clone()).unwrap();
    let mut re = RegExp::new(
        pin["source"].as_str().unwrap(),
        pin["flags"].as_str().unwrap(),
    )
    .unwrap();
    let mut s = StringStream::new(&units, TAB, 2);
    let Some(RegExpMatch::Single(m)) = s.try_match_regex(&mut re, true).unwrap() else {
        panic!("missing full-fold reference");
    };
    assert!(m.named_captures().eq([("pair", Some(&units[..3]))]));
    assert!(m.indices().unwrap().eq([Some(0..7), Some(0..3)]));
    assert_eq!((s.pos, re.last_index), (7, 7));
}

#[test]
fn budgets_are_errors_not_a_change_of_regex_dialect() {
    let nested = format!("{}a{}", "(?:".repeat(512), ")".repeat(512));
    assert!(matches!(
        RegExp::new(&nested, "v"),
        Err(RegExpError::ResourceLimit)
    ));
    let mut line = vec![97; 128];
    line.push(98);
    let mut regex = RegExp::new(r"^(a|aa)+\1$", "y").unwrap();
    let mut s = StringStream::new(&line, TAB, 2);
    assert!(matches!(
        s.try_match_regex(&mut regex, true),
        Err(RegExpError::ResourceLimit)
    ));
    assert_eq!((s.pos, regex.last_index), (0, 0));
    let deep_set = format!("{}a{}", "[".repeat(256), "]".repeat(256));
    assert!(matches!(
        RegExp::new(&deep_set, "v"),
        Err(RegExpError::ResourceLimit)
    ));
    // A global operation may have matched a prefix before it exhausts work.
    line.insert(0, 35);
    let mut s = StringStream::new(&line, TAB, 2);
    let mut re = RegExp::new(r"#|(a|aa)+\1$", "g").unwrap();
    re.last_index = 9;
    assert!(matches!(
        s.try_match_regex(&mut re, true),
        Err(RegExpError::ResourceLimit)
    ));
    assert_eq!((s.pos, re.last_index), (0, 9));
}
