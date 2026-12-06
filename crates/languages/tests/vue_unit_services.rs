use std::{ops::Range, sync::Arc};

use codemirror_autocomplete::brackets::utf16::CloseBracketData;
use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::language::{
    css::css_language,
    html::{html_language, html_syntax_utf16},
    javascript::javascript_language,
    lezer::{select_lr_parent_syntax_utf16, unit_highlight_snapshot},
    utf16::{
        BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
    },
    vue::{vue_syntax_utf16, vue_utf16_extension},
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = (Value, EditorState)> {
    include_str!("fixtures/vue_unit_services.jsonl")
        .lines()
        .skip(1)
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
            let text =
                Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
            let state = EditorState::new_with_extensions(
                TextInput::Text(&text),
                EditorSelection::single(0, 0),
                Extension::group([
                    vue_utf16_extension(),
                    StateConfig::default().with_line_separator(&[124]).into(),
                    html_language().utf16_data(LanguageData::default().with("probe", 'H')),
                    css_language().utf16_data(LanguageData::default().with("probe", 'C')),
                    javascript_language(Default::default())
                        .utf16_data(LanguageData::default().with("probe", 'J')),
                ]),
            )
            .unwrap();
            (row, state)
        })
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn mounted_editor_queries_match_the_offline_vue_pin() {
    let mut failures = Vec::new();
    for (row, state) in fixtures() {
        let label = &row["label"];
        let mut check = |kind: &str, query: &Value, actual: Value, expected: &Value| {
            if &actual != expected {
                failures.push(format!("{label}: {kind} {query}, got {actual}"));
            }
        };
        for q in row["folds"].as_array().unwrap() {
            let line = at(&q[0][0])..at(&q[0][1]);
            check("fold", q, json!(foldable(&state, line).map(span)), &q[1]);
        }
        let indent = IndentContext::new(&state, IndentOptions::default()).unwrap();
        for q in row["indent"].as_array().unwrap() {
            check(
                "indent",
                q,
                json!(get_indentation(&indent, at(&q[0])).unwrap()),
                &q[1],
            );
        }
        for q in row["brackets"].as_array().unwrap() {
            let side = if q[1] == -1 {
                Assoc::Before
            } else {
                Assoc::After
            };
            let hit = match_brackets(&state, at(&q[0]), side, BracketConfig::default()).unwrap();
            check(
                "bracket",
                q,
                json!(hit.map(|hit| (span(hit.start), hit.end.map(span), hit.matched))),
                &q[2],
            );
        }
        for q in row["selection"].as_array().unwrap() {
            let pos = at(&q[0]);
            let selected = state
                .update(
                    &ChangeSet::of(state.text().len(), []).unwrap(),
                    Some(EditorSelection::single(pos, pos)),
                )
                .unwrap()
                .state;
            let result = select_lr_parent_syntax_utf16(&selected)
                .unwrap()
                .map(|plan| {
                    let main = plan.selection.unwrap().main();
                    [main.from(), main.to()]
                });
            check("parent", q, json!(result), &q[1]);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn switching_languages_does_not_leak_vue_data_and_edits_keep_retained_syntax() {
    let input = "<p :x='f(1)'>text</p>".encode_utf16().collect::<Vec<_>>();
    let text = Text::from_lines(&[&input]).unwrap();
    let slot = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        slot.of(vue_utf16_extension()),
    )
    .unwrap();
    let vue = vue_syntax_utf16(&state).unwrap().unwrap();
    let js = javascript_language(Default::default());
    let expr = vue.templates()[0].expressions()[0].range();
    assert!(
        js.is_active_at_utf16(&state, expr.start, Assoc::After)
            .unwrap()
    );
    let unchanged = state
        .update(&ChangeSet::of(text.len(), []).unwrap(), None)
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &vue,
        &vue_syntax_utf16(&unchanged).unwrap().unwrap()
    ));

    let change = Change::new(3..4, Text::from_lines(&[&[b'd' as u16]]).unwrap());
    let edited = state
        .update(&ChangeSet::of(text.len(), [change]).unwrap(), None)
        .unwrap()
        .state;
    assert!(
        !js.is_active_at_utf16(&edited, expr.start, Assoc::After)
            .unwrap()
    );
    assert!(
        js.is_active_at_utf16(&state, expr.start, Assoc::After)
            .unwrap()
    );

    let mut plan = TransactionPlan::new(ChangeSet::of(text.len(), []).unwrap());
    plan.effects
        .push(slot.reconfigure(html_language().with_stock_mounts().utf16_extension()));
    let html = plan.apply(&state).unwrap().state;
    assert!(html_syntax_utf16(&html).unwrap().is_some());
    assert!(vue_syntax_utf16(&html).unwrap().is_none());
    assert!(
        html.language_data_at::<CloseBracketData>("closeBrackets", 0, Assoc::After)
            .unwrap()
            .is_empty()
    );
    assert!(
        !js.is_active_at_utf16(&html, expr.start, Assoc::After)
            .unwrap()
    );
}

#[test]
fn positional_data_and_regions_match_the_offline_vue_pin() {
    let (html, css, js) = (
        html_language(),
        css_language(),
        javascript_language(Default::default()),
    );
    for (row, state) in fixtures() {
        let label = &row["label"];
        let regions = [
            html.find_regions_utf16(&state).unwrap(),
            css.find_regions_utf16(&state).unwrap(),
            js.find_regions_utf16(&state).unwrap(),
        ];
        assert_eq!(
            json!(regions.map(|ranges| ranges.into_iter().map(span).collect::<Vec<_>>())),
            row["regions"],
            "{label}"
        );
        let mut directed = row["data"].as_str().unwrap().chars();
        let mut neutral = row["neutral"].as_str().unwrap().chars();
        let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        let comment = |line: Option<&str>, open, close| CommentTokens {
            line: line.map(units),
            block: Some((units(open), units(close))),
        };
        for at in 0..=state.text().len() {
            for (numeric, side, entry) in [
                (-1.0, Some(Assoc::Before), directed.next().unwrap()),
                (0.0, None, neutral.next().unwrap()),
                (1.0, Some(Assoc::After), directed.next().unwrap()),
            ] {
                let probe = if entry == 'X' { 'J' } else { entry };
                let point = format!("{label} at {at} side {numeric}");
                assert_eq!(
                    state
                        .language_data_at_with_side::<char>("probe", at, numeric)
                        .unwrap(),
                    (probe != '-')
                        .then_some(probe)
                        .into_iter()
                        .collect::<Vec<_>>(),
                    "{point}"
                );
                if let Some(side) = side {
                    assert_eq!(
                        [
                            html.is_active_at_utf16(&state, at, side).unwrap(),
                            css.is_active_at_utf16(&state, at, side).unwrap(),
                            js.is_active_at_utf16(&state, at, side).unwrap(),
                        ],
                        ['H', 'C', 'J'].map(|kind| kind == probe),
                        "{point}"
                    );
                }
                assert_eq!(
                    state
                        .language_data_at_with_side::<CommentTokens>("commentTokens", at, numeric)
                        .unwrap(),
                    match entry {
                        'H' => vec![comment(None, "<!--", "-->")],
                        'C' => vec![comment(None, "/*", "*/")],
                        'J' => vec![comment(Some("//"), "/*", "*/")],
                        'X' => vec![comment(None, "{/*", "*/}"), comment(Some("//"), "/*", "*/")],
                        '-' => Vec::new(),
                        _ => panic!("unknown data code {entry}"),
                    },
                    "{point}: comments"
                );
                let brackets: Option<&[&str]> = match probe {
                    'H' => Some(&["{", "\""]),
                    'J' => Some(&["(", "[", "{", "'", "\"", "`"]),
                    _ => None,
                };
                assert_eq!(
                    state
                        .language_data_at_with_side::<CloseBracketData>(
                            "closeBrackets",
                            at,
                            numeric
                        )
                        .unwrap()
                        .into_iter()
                        .map(|data| data.brackets)
                        .collect::<Vec<_>>(),
                    brackets
                        .map(|parts| Some(parts.iter().map(|part| units(part)).collect()))
                        .into_iter()
                        .collect::<Vec<_>>(),
                    "{point}: brackets"
                );
            }
        }
        assert!(
            directed.next().is_none() && neutral.next().is_none(),
            "{label}"
        );
    }
}

#[test]
fn configured_highlights_match_the_offline_vue_pin() {
    for (row, state) in fixtures() {
        let label = &row["label"];
        let snapshot = unit_highlight_snapshot(&state).unwrap().unwrap();
        let mut tags: Vec<(usize, usize, String)> = Vec::new();
        for item in snapshot.highlights(0..state.text().len()).unwrap() {
            let names = item
                .tags
                .iter()
                .map(|tag| {
                    let mut name = tag.name().to_owned();
                    for modifier in tag.modifiers() {
                        name.push_str(&format!(".{modifier:?}").to_ascii_lowercase());
                    }
                    name
                })
                .collect::<Vec<_>>()
                .join(" ");
            if let Some(last) = tags
                .last_mut()
                .filter(|last| last.1 == item.range.start && last.2 == names)
            {
                last.1 = item.range.end;
            } else {
                tags.push((item.range.start, item.range.end, names));
            }
        }
        assert_eq!(json!(tags), row["highlights"], "{label}");
        for (index, pair) in state.text().to_units().windows(2).enumerate() {
            if matches!(pair, [0xd800..=0xdbff, 0xdc00..=0xdfff]) {
                let half = index + 1..index + 2;
                let actual = snapshot
                    .highlights(half.clone())
                    .unwrap()
                    .map(|s| s.range)
                    .collect::<Vec<_>>();
                let tagged = tags
                    .iter()
                    .any(|&(start, end, _)| (start..end).contains(&half.start));
                assert_eq!(
                    actual,
                    tagged.then_some(half).into_iter().collect::<Vec<_>>(),
                    "{label}"
                );
            }
        }
        assert!(snapshot.highlights(0..state.text().len() + 1).is_none());
        let syntax = vue_syntax_utf16(&state).unwrap().unwrap();
        for template in syntax.templates() {
            for expr in template
                .expressions()
                .iter()
                .filter(|expr| !expr.range().is_empty())
            {
                assert_eq!(
                    snapshot.highlight_context(expr.range()),
                    expr.tree().highlight_context(),
                    "{label}"
                );
                if expr.range().start > template.range().start {
                    assert_eq!(
                        snapshot.highlight_context(expr.range().start - 1..expr.range().start + 1),
                        None,
                        "{label}: crosses an expression boundary"
                    );
                }
            }
        }
    }
}
