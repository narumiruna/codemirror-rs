use std::{cmp::Ordering, ops::Range, ptr, sync::Arc};

use codemirror_rs::{
    EditError,
    autocomplete::utf16::{
        Completion, CompletionResult, CompletionSession, MatchMode, PickedCompletion,
        ReadyCompletionResult, rank_completions_in_state_by,
        rank_completions_in_state_with_matches_by,
    },
    utf16::{EditorSelection, EditorState, StateConfig, Text, TextInput},
};
use serde_json::{Value, json};

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn spans(ranges: &[Range<usize>]) -> Vec<[usize; 2]> {
    ranges
        .iter()
        .map(|range| [range.start, range.end])
        .collect()
}

#[test]
fn custom_highlights_follow_the_pinned_callback_order() {
    let mut rows = include_str!("fixtures/completion_match_ranges_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    assert_eq!(
        rows.next().unwrap()["package"],
        "@codemirror/autocomplete@6.20.4"
    );
    for case in rows {
        let name = case["name"].as_str().unwrap();
        let lines = case["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(units)
            .collect::<Vec<_>>();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let config = if case["separator"].is_null() {
            StateConfig::default()
        } else {
            StateConfig::default().with_line_separator(&units(&case["separator"]))
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            config.into(),
        )
        .unwrap();
        let source_specs = case["sources"].as_array().unwrap();
        let labels = source_specs
            .iter()
            .map(|source| {
                source["options"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|option| {
                        (
                            units(&option["label"]),
                            (!option["displayLabel"].is_null())
                                .then(|| units(&option["displayLabel"])),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let options = source_specs
            .iter()
            .zip(&labels)
            .map(|(source, labels)| {
                source["options"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(labels)
                    .map(|(option, (label, display))| Completion {
                        display_label: display.as_deref(),
                        boost: option["boost"].as_i64().map(|n| i32::try_from(n).unwrap()),
                        ..Completion::new(label)
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let sources = source_specs
            .iter()
            .zip(&options)
            .map(|(source, options)| {
                let [from, to]: [usize; 2] =
                    serde_json::from_value(source["range"].clone()).unwrap();
                CompletionResult {
                    range: from..to,
                    options,
                    filter: source["filter"] == true,
                }
            })
            .collect::<Vec<_>>();
        let find = |source: usize, option: &Completion<'_>| {
            options[source]
                .iter()
                .position(|item| ptr::eq(item, option))
        };
        let compare = |_: &Completion<'_>, _: &Completion<'_>| Ordering::Equal;
        let mut calls = Vec::new();
        let mut get_ranges = |source: usize, index: usize, found: Option<&[Range<usize>]>| {
            if source_specs[source]["custom"] != true {
                return None;
            }
            calls.push(json!([source, index, found.map(spans)]));
            let ranges: Vec<[usize; 2]> =
                serde_json::from_value(source_specs[source]["options"][index]["ranges"].clone())
                    .unwrap();
            Some(ranges.into_iter().map(|[from, to]| from..to).collect())
        };
        for field in ["custom", "stock"] {
            let result = if field == "custom" {
                rank_completions_in_state_with_matches_by(
                    &state,
                    &sources,
                    MatchMode::Strict,
                    |source, option, found| {
                        get_ranges(source, find(source, option).unwrap(), found)
                    },
                    compare,
                )
            } else {
                rank_completions_in_state_by(&state, &sources, MatchMode::Strict, compare)
            }
            .unwrap();
            let projected = result
                .iter()
                .map(|row| {
                    let (source, index) = (0..sources.len())
                        .find_map(|source| {
                            find(source, row.completion).map(|index| (source, index))
                        })
                        .unwrap();
                    assert_eq!(row.range, sources[source].range, "{name}");
                    json!([source, index, row.score, spans(&row.match_ranges)])
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(projected), case[field], "{name} {field}");
        }
        let items = options
            .iter()
            .map(|source| {
                source
                    .iter()
                    .map(|option| Arc::new(PickedCompletion::from(option)))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let ready = sources
            .iter()
            .zip(&items)
            .map(|(source, items)| ReadyCompletionResult {
                range: source.range.clone(),
                options: items,
                filter: source.filter,
                commit_characters: &[],
            })
            .collect::<Vec<_>>();
        let mut session = CompletionSession::new(true);
        session
            .publish_with_matches(
                &state,
                &ready,
                MatchMode::Strict,
                |source, item, found| {
                    let index = items[source]
                        .iter()
                        .position(|current| ptr::eq(current.as_ref(), item))
                        .unwrap();
                    get_ranges(source, index, found)
                },
                compare,
            )
            .unwrap();
        let expected = case["custom"].as_array().unwrap();
        assert_eq!(session.rows().len(), expected.len(), "{name}");
        for (row, expected) in session.rows().iter().zip(expected) {
            let source = expected[0].as_u64().unwrap() as usize;
            let index = expected[1].as_u64().unwrap() as usize;
            assert!(Arc::ptr_eq(&row.item, &items[source][index]), "{name}");
            assert_eq!(row.range, sources[source].range, "{name}");
            assert_eq!(json!(row.score), expected[2], "{name}");
            assert_eq!(json!(spans(&row.match_ranges)), expected[3], "{name}");
        }
        let expected = case["calls"].as_array().unwrap();
        assert_eq!(calls.len(), 2 * expected.len(), "{name}");
        assert_eq!(&calls[..expected.len()], expected, "{name} rank");
        assert_eq!(&calls[expected.len()..], expected, "{name} ready");
    }
}

#[test]
fn custom_ranges_cannot_exceed_the_visible_label() {
    let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
    let options = [Completion {
        display_label: Some(&[65]),
        ..Completion::new(&[65, 66])
    }];
    let source = CompletionResult {
        range: 0..0,
        options: &options,
        filter: false,
    };
    let compare = |_: &Completion<'_>, _: &Completion<'_>| Ordering::Equal;
    for invalid in [0..2, Range { start: 1, end: 0 }] {
        assert_eq!(
            rank_completions_in_state_with_matches_by(
                &state,
                std::slice::from_ref(&source),
                MatchMode::Strict,
                |_, _, _| Some(std::iter::once(invalid.clone()).collect()),
                compare
            ),
            Err(EditError::InvalidRange)
        );
    }
}
