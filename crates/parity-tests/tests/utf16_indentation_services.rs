use std::{
    collections::BTreeMap,
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Assoc, Precedence, Transaction,
    utf16::{
        ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        commands::{
            IndentSelection, delete_char_backward, indent_selection, insert_blank_line,
            insert_newline_and_indent, insert_newline_and_indent_with,
        },
        language::{
            INDENT_UNIT, IndentContext, IndentDecision, IndentOptions, IndentStyle,
            get_indentation, indent_range, indent_service,
        },
    },
};
use serde_json::{Value, json};

fn pos(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn selected(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| {
            json!([
                range.anchor(),
                range.head(),
                match range.assoc() {
                    Some(Assoc::Before) => -1,
                    Some(Assoc::After) => 1,
                    None => 0,
                },
                range.bidi_level(),
                range.goal_column()
            ])
        })
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

fn make_state(row: &Value, calls: &Arc<Mutex<Vec<Value>>>) -> EditorState {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let sep: Vec<_> = row["separator"]
        .as_str()
        .unwrap_or("")
        .encode_utf16()
        .collect();
    let tab = NonZeroUsize::new(row["tab"].as_u64().unwrap_or(4) as usize).unwrap();
    let mut extensions = vec![
        StateConfig::new(&sep, true)
            .with_tab_size(tab)
            .with_read_only(row["readOnly"] == true)
            .into(),
    ];
    if let Some(style) = row["indent"].as_str() {
        extensions.push(INDENT_UNIT.of(IndentStyle::parse(style).unwrap()));
    }
    if let Some(style) = row["preferred"].as_str() {
        extensions.push(
            INDENT_UNIT
                .of(IndentStyle::parse(style).unwrap())
                .with_precedence(Precedence::High),
        );
    }
    for rule in row["rules"].as_array().into_iter().flatten() {
        let precedence = match rule["prec"].as_str() {
            Some("high") => Precedence::High,
            Some("low") => Precedence::Low,
            _ => Precedence::Default,
        };
        let log = calls.clone();
        let rule = rule.clone();
        let ext = indent_service(move |cx, at| {
            let double = cx.options().simulate_double_break;
            log.lock()
                .unwrap()
                .push(json!([rule["id"], at, cx.simulated_break(), double]));
            if rule["at"]
                .as_array()
                .is_some_and(|range| !(pos(&range[0])..=pos(&range[1])).contains(&at))
                || rule["onlyDouble"] == true && !double
            {
                return IndentDecision::Defer;
            }
            if rule["previous"] == true {
                return IndentDecision::Column(if at == 0 {
                    3
                } else {
                    cx.line_indent(at - 1, Assoc::Before).unwrap() + 2
                });
            }
            match rule["value"].as_u64() {
                Some(value) => IndentDecision::Column(value as usize),
                None => IndentDecision::Inherit,
            }
        });
        extensions.push(ext.with_precedence(precedence));
    }
    let ranges = row["before"]["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            EditorSelection::range(
                pos(&r[0]),
                pos(&r[1]),
                Some(4.5),
                Some(1),
                Some(Assoc::Before),
            )
        })
        .collect();
    let selection = EditorSelection::new(ranges, pos(&row["before"]["main"])).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        selection,
        Extension::group(extensions),
    )
    .unwrap()
}

#[test]
fn lossless_indentation_context_and_commands_match_pinned_language() {
    for line in include_str!("fixtures/utf16_indentation_services.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let state = make_state(&row, &calls);
        assert_eq!(
            selected(state.selection()),
            row["before"],
            "{name}: starting selection"
        );
        let expected = &row["result"];
        if let Some(queries) = row["queries"].as_array() {
            let overrides: BTreeMap<_, _> = row["override"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|pair| (pos(&pair[0]), pos(&pair[1])))
                .collect();
            let lookup = |start| overrides.get(&start).copied();
            let cx = IndentContext::new(
                &state,
                IndentOptions {
                    simulate_break: row["br"].as_u64().map(|value| value as usize),
                    simulate_double_break: row["double"] == true,
                    override_indentation: Some(&lookup),
                },
            )
            .unwrap();
            assert_eq!(json!(cx.unit()), expected["unit"], "{name}: unit");
            assert_eq!(
                json!(cx.indent_string(13)),
                expected["indentString"],
                "{name}: indent string"
            );
            assert_eq!(
                json!(cx.simulated_break()),
                expected["breakAt"],
                "{name}: reported break"
            );
            for (query, expected) in queries.iter().zip(expected["queries"].as_array().unwrap()) {
                let at = pos(&query[0]);
                let bias = if query[1] == -1 {
                    Assoc::Before
                } else {
                    Assoc::After
                };
                let line = cx.line_at(at, bias).unwrap();
                assert_eq!(
                    json!([
                        line.range.start,
                        line.text.to_units(),
                        cx.text_after_pos(at, bias),
                        cx.column(at, bias),
                        cx.line_indent(at, bias),
                        get_indentation(&cx, at).unwrap()
                    ]),
                    *expected,
                    "{name}: {query}"
                );
            }
        } else if let Some(range) = row["range"].as_array() {
            let changes = indent_range(&state, pos(&range[0])..pos(&range[1])).unwrap();
            let wire = ChangeSet::from_json(expected["changes"].as_str().unwrap()).unwrap();
            assert_eq!(changes, wire, "{name}: indent range changes");
            assert_eq!(
                json!(changes.apply(state.text()).unwrap().to_lines()),
                expected["lines"],
                "{name}: indent range text"
            );
        } else {
            let (handled, plan) = match row["op"].as_str().unwrap() {
                "enter" => {
                    let plan = if row["json"] == true {
                        let gap = row["gap"]
                            .as_array()
                            .map(|pair| pos(&pair[0])..pos(&pair[1]));
                        insert_newline_and_indent_with(
                            &state,
                            |cx, at| {
                                assert_eq!(
                                    cx.simulated_break(),
                                    Some(at),
                                    "{name}: syntax callback break"
                                );
                                assert!(
                                    !cx.options().simulate_double_break,
                                    "{name}: service set the double-break column"
                                );
                                Some(pos(&row["syntaxColumn"]))
                            },
                            |_| gap.clone(),
                        )
                    } else {
                        insert_newline_and_indent(&state)
                    }
                    .unwrap();
                    (plan.is_some(), plan)
                }
                "blank" => {
                    let plan = insert_blank_line(&state).unwrap();
                    (plan.is_some(), plan)
                }
                "selection" => match indent_selection(&state).unwrap() {
                    IndentSelection::ReadOnly => (false, None),
                    IndentSelection::Unchanged => (true, None),
                    IndentSelection::Changed(plan) => (true, Some(plan)),
                },
                _ => panic!("unknown command: {name}"),
            };
            assert_eq!(json!(handled), expected["handled"], "{name}: handled");
            assert_eq!(
                plan.is_none(),
                expected["dispatch"].is_null(),
                "{name}: dispatched"
            );
            if let Some(plan) = plan {
                let expected = &expected["dispatch"];
                let decode = |key| ChangeSet::from_json(expected[key].as_str().unwrap()).unwrap();
                assert_eq!(plan.changes, decode("changes"), "{name}: changes");
                let applied = state
                    .resolve_transaction(&[plan.as_spec()])
                    .unwrap()
                    .apply(&state)
                    .unwrap();
                assert_eq!(applied.inverse, decode("inverse"), "{name}: inverse");
                assert_eq!(
                    applied.inverse.apply(applied.state.text()).unwrap(),
                    *state.text(),
                    "{name}: restored text"
                );
                assert_eq!(
                    json!(applied.state.text().to_lines()),
                    expected["lines"],
                    "{name}: text"
                );
                assert_eq!(
                    selected(applied.state.selection()),
                    expected["selection"],
                    "{name}: selection"
                );
                assert_eq!(
                    json!(applied.scroll_into_view),
                    expected["scroll"],
                    "{name}: reveal"
                );
                assert_eq!(
                    json!(applied.annotation(Transaction::user_event_annotation())),
                    expected["event"],
                    "{name}: event"
                );
            }
        }
        assert_eq!(
            json!(*calls.lock().unwrap()),
            row["calls"],
            "{name}: service calls"
        );
    }
}

#[test]
fn bracket_gap_must_be_whitespace_on_the_same_stored_line() {
    let text =
        Text::from_lines(&[&[b'{' as u16, b' ' as u16, b'x' as u16], &[b'}' as u16]]).unwrap();
    let state = EditorState::new(text, EditorSelection::single(1, 1)).unwrap();
    let expected = insert_newline_and_indent(&state).unwrap().unwrap();
    for gap in [1..3, 1..4, 0..1, 2..2, 1..99] {
        let applied = insert_newline_and_indent_with(
            &state,
            |cx, pos| {
                assert!(!cx.options().simulate_double_break);
                assert_eq!(pos, 1);
                None
            },
            |_| Some(gap.clone()),
        )
        .unwrap()
        .unwrap();
        assert_eq!(applied.changes, expected.changes, "{gap:?}");
    }
}

#[test]
fn backspace_uses_the_lossless_indentation_facet() {
    let key = INDENT_UNIT.of(IndentStyle::parse("    ").unwrap());
    let original: Vec<_> = "    x".encode_utf16().collect();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&original),
        EditorSelection::single(4, 4),
        key,
    )
    .unwrap();
    let plan = delete_char_backward(&state).unwrap().unwrap();
    let applied = plan.apply(&state).unwrap();
    assert_eq!(applied.state.text().to_units(), [u16::from(b'x')]);
    assert_eq!(applied.state.selection().main().head(), 0);
}
