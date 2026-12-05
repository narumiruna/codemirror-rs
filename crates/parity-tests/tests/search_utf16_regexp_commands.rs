//! Replay pinned regex commands without UTF-8 conversion.

use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Assoc,
    utf16::{
        ChangeSet, EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput,
        search::{
            RegExpCommandError, RegExpError, RegExpQueryOptions, StateRegExpCursor,
            find_next_regexp, find_next_regexp_with_options, find_previous_regexp,
            find_previous_regexp_with_options, replace_all_regexp_command,
            replace_all_regexp_command_with_options, replace_next_regexp,
            replace_next_regexp_with_options, select_regexp_matches,
            select_regexp_matches_with_options,
        },
    },
};
use serde_json::{Value, json};

fn wire(changes: &ChangeSet) -> Vec<Value> {
    changes
        .sections()
        .map(|(size, insert)| match insert {
            None => json!(size),
            Some(insert) if insert.is_empty() => json!([size]),
            Some(insert) => {
                let mut part = vec![json!(size)];
                part.extend(insert.to_lines().into_iter().map(|line| json!(line)));
                json!(part)
            }
        })
        .collect()
}

fn range(range: SelectionRange) -> (usize, usize, i32) {
    let assoc = match range.assoc() {
        Some(Assoc::Before) => -1,
        Some(Assoc::After) => 1,
        None => 0,
    };
    (range.anchor(), range.head(), assoc)
}

fn selection(selection: &EditorSelection, repeat: usize, name: &str) -> Value {
    let ranges: Vec<_> = selection.ranges().iter().copied().map(range).collect();
    let main = selection.main_index();
    if repeat != 0 {
        // The fixture compresses uniform ranges. Check each one before comparing counts.
        for (i, range) in ranges.iter().enumerate() {
            assert_eq!(*range, (i, i + 1, -1), "{name}");
        }
        json!({"main": main, "ranges": ranges.len()})
    } else {
        json!({"main": main, "ranges": ranges})
    }
}

#[test]
fn replay_regex_command_transactions_in_units() {
    for line in include_str!("fixtures/search_utf16_regexp_commands.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let repeat = serde_json::from_value(row["repeat"].clone()).unwrap();
        let mut lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        if repeat != 0 {
            lines = vec![vec![u16::from(b'x'); repeat]];
        }
        let pad = serde_json::from_value(row["pad"].clone()).unwrap();
        lines
            .last_mut()
            .unwrap()
            .extend(std::iter::repeat_n(u16::from(b'x'), pad));
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let before: Vec<[usize; 2]> = serde_json::from_value(row["before"].clone()).unwrap();
        let selection_before = EditorSelection::new(
            before
                .into_iter()
                .map(|[anchor, head]| SelectionRange::new(anchor, head))
                .collect(),
            serde_json::from_value(row["main"].clone()).unwrap(),
        )
        .unwrap();
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let config = StateConfig::new(&separator, row["multi"].as_bool().unwrap())
            .with_read_only(row["readOnly"] == true);
        let state =
            EditorState::new_with_config(TextInput::Text(&doc), selection_before, config).unwrap();
        let pattern: Vec<u16> = serde_json::from_value(row["pattern"].clone()).unwrap();
        let ignore_case = row["ignoreCase"].as_bool().unwrap();
        let action = row["action"].as_str().unwrap();
        let command = match action {
            "replaceAll" | "replaceNext" => {
                let replacement: Vec<u16> =
                    serde_json::from_value(row["replacement"].clone()).unwrap();
                let replace = if action == "replaceAll" {
                    replace_all_regexp_command
                } else {
                    replace_next_regexp
                };
                replace(
                    &state,
                    &pattern,
                    &replacement,
                    ignore_case,
                    row["literal"] == true,
                )
            }
            "findNext" => find_next_regexp(&state, &pattern, ignore_case),
            "findPrevious" => find_previous_regexp(&state, &pattern, ignore_case),
            "selectMatches" => select_regexp_matches(&state, &pattern, ignore_case),
            _ => panic!("unknown command: {action}"),
        }
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        let expected = &row["result"];
        assert_eq!(command.is_some(), !expected.is_null(), "{name}");
        let Some(command) = command else { continue };
        let scroll = command.scroll_target().map(range);
        assert_eq!(
            command.transaction.scroll_into_view,
            scroll.is_some(),
            "{name}"
        );
        assert_eq!(command.transaction.changes.length(), doc.len(), "{name}");
        let changes = wire(&command.transaction.changes);
        let selected = command
            .transaction
            .selection
            .as_ref()
            .map(|sel| selection(sel, repeat, name));
        let tx = command.transaction.apply(&state).unwrap();
        let lines = if action.starts_with("replace") {
            Some(tx.state.text().to_lines())
        } else {
            assert_eq!(tx.state.text(), &doc, "{name}");
            None
        };
        assert_eq!(
            json!({
                "changes": changes,
                "inverse": wire(&tx.inverse),
                "lines": lines,
                "selected": selected,
                "selection": selection(tx.state.selection(), repeat, name),
                "scroll": scroll,
                "event": command.user_event,
            }),
            *expected,
            "{name}"
        );
        let undo = tx
            .state
            .update(&tx.inverse, Some(state.selection().clone()))
            .unwrap();
        assert_eq!(undo.state, state, "{name}");
    }
}

#[test]
fn regex_options_match_pinned_windows_and_callback_order() {
    for line in include_str!("fixtures/search_utf16_regexp_options.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let action = row["action"].as_str().unwrap();
        let pad = serde_json::from_value(row["pad"].clone()).unwrap();
        let mut lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        lines
            .last_mut()
            .unwrap()
            .extend(std::iter::repeat_n(u16::from(b'x'), pad));
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let [anchor, head]: [usize; 2] = serde_json::from_value(row["selection"].clone()).unwrap();
        let initial = EditorSelection::single(anchor, head);
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let mut config = StateConfig::new(&separator, true).with_read_only(row["readOnly"] == true);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let extra: Option<Vec<u16>> = serde_json::from_value(row["extra"].clone()).unwrap();
        if let Some(extra) = extra {
            let sink = calls.clone();
            let extra: Arc<[u16]> = extra.into();
            config = config.with_word_characters(move |_, at| {
                sink.lock().unwrap().push(json!(["word", at, -1]));
                (at == head).then(|| extra.clone())
            });
        }
        let state = EditorState::new_with_config(TextInput::Text(&doc), initial, config).unwrap();
        let pattern: Vec<u16> = serde_json::from_value(row["pattern"].clone()).unwrap();
        let replacement: Vec<u16> = serde_json::from_value(row["replacement"].clone()).unwrap();
        let reject: Option<Vec<usize>> = serde_json::from_value(row["reject"].clone()).unwrap();
        let test = |units: &[u16], state: &EditorState, at: Range<usize>| {
            calls.lock().unwrap().push(json!([
                "test",
                units,
                at.start,
                at.end,
                state.selection().main().head(),
                state.text().len(),
            ]));
            !reject.as_ref().unwrap().contains(&at.start)
        };
        let options = RegExpQueryOptions {
            ignore_case: row["caseInsensitive"] == true,
            whole_word: row["wholeWord"] == true,
            test: reject.as_ref().map(|_| &test as &_),
        };
        let result = if action == "cursor" {
            let start = serde_json::from_value(row["from"].clone()).unwrap();
            let end = serde_json::from_value(row["to"].clone()).unwrap();
            let cursor = StateRegExpCursor::new(&state, &pattern, start..end, options).unwrap();
            json!(
                cursor
                    .map(|hit| json!([hit.range.start, hit.range.end, hit.captures[0]]))
                    .collect::<Vec<_>>()
            )
        } else {
            let plan = match action {
                "findNext" => find_next_regexp_with_options(&state, &pattern, options),
                "findPrevious" => find_previous_regexp_with_options(&state, &pattern, options),
                "replaceNext" => {
                    replace_next_regexp_with_options(&state, &pattern, &replacement, false, options)
                }
                "replaceAll" => replace_all_regexp_command_with_options(
                    &state,
                    &pattern,
                    &replacement,
                    false,
                    options,
                ),
                "selectMatches" => select_regexp_matches_with_options(&state, &pattern, options),
                _ => unreachable!(),
            }
            .unwrap_or_else(|error| panic!("{name}: {error}"));
            json!(plan.map(|plan| {
                let scroll = plan.scroll_target().map(range);
                let changes = plan.transaction.changes.to_json();
                let selected = plan.transaction.selection.as_ref().map(|selected| selection(selected, 0, name));
                let applied = plan.transaction.apply(&state).unwrap();
                json!({
                    "changes": changes, "inverse": applied.inverse.to_json(), "selection": selected,
                    "doc": applied.state.text().to_json(), "scroll": scroll, "event": plan.user_event,
                })
            }))
        };
        assert_eq!(result, row["result"], "{name}: result");
        assert_eq!(json!(*calls.lock().unwrap()), row["calls"], "{name}: calls");
    }
}

#[test]
fn regex_commands_ignore_empty_patterns_and_report_pattern_errors() {
    let doc = Text::from_lines(&[&[0xd83d, 0xde00]]).unwrap();
    let state = EditorState::new(doc, EditorSelection::single(1, 2)).unwrap();
    assert!(
        replace_all_regexp_command(&state, &[], &[0xd800], false, false)
            .unwrap()
            .is_none()
    );
    for command in [
        select_regexp_matches,
        find_next_regexp,
        find_previous_regexp,
    ] {
        assert!(command(&state, &[], false).unwrap().is_none());
    }
    assert!(
        replace_next_regexp(&state, &[], &[], false, false)
            .unwrap()
            .is_none()
    );
    for pattern in ["(", "(?=.+)."] {
        let pattern: Vec<_> = pattern.encode_utf16().collect();
        let error = select_regexp_matches(&state, &pattern, false).unwrap_err();
        assert!(matches!(
            error,
            RegExpCommandError::Search(RegExpError::Pattern(_))
        ));
        assert_eq!(
            replace_all_regexp_command(&state, &pattern, &[], false, false).unwrap_err(),
            error
        );
    }
}
