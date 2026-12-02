//! Replay the pinned literal commands with whole-word rules and candidate tests.

use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_rs::{
    Assoc,
    utf16::{
        ChangeSet, EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput,
        search::{
            LiteralQueryOptions, find_next_with_options, find_previous_with_options,
            replace_all_command_with_options, replace_next_with_options,
            select_matches_with_options,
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

fn selection(sel: &EditorSelection) -> Value {
    let ranges: Vec<_> = sel.ranges().iter().copied().map(range).collect();
    json!({"main": sel.main_index(), "ranges": ranges})
}

#[test]
fn literal_command_options_match_pinned_transactions_and_candidate_trace() {
    for line in include_str!("fixtures/search_utf16_literal_command_options.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let action = row["action"].as_str().unwrap();
        let mut lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let pad: usize = serde_json::from_value(row["pad"].clone()).unwrap();
        lines
            .last_mut()
            .unwrap()
            .splice(0..0, std::iter::repeat_n(u16::from(b' '), pad));
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let before: Vec<[usize; 2]> = serde_json::from_value(row["before"].clone()).unwrap();
        let before = EditorSelection::new(
            before
                .into_iter()
                .map(|[a, h]| SelectionRange::new(a, h))
                .collect(),
            serde_json::from_value(row["main"].clone()).unwrap(),
        )
        .unwrap();

        let trace = Arc::new(Mutex::new(Vec::new()));
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let mut config = StateConfig::new(&separator, true).with_read_only(row["readOnly"] == true);
        if let Some(word_at) =
            serde_json::from_value::<Option<usize>>(row["wordAt"].clone()).unwrap()
        {
            let extra: Arc<[u16]> = serde_json::from_value::<Vec<u16>>(row["extra"].clone())
                .unwrap()
                .into();
            let trace = trace.clone();
            config = config.with_word_characters(move |_, at| {
                trace.lock().unwrap().push(json!(["word", at]));
                (at == word_at).then(|| extra.clone())
            });
        }
        let state = EditorState::new_with_config(TextInput::Text(&doc), before, config).unwrap();
        let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
        let replacement: Vec<u16> = serde_json::from_value(row["replacement"].clone()).unwrap();
        let reject: Option<Vec<usize>> = serde_json::from_value(row["reject"].clone()).unwrap();
        let test = |units: &[u16], original: &EditorState, hit: Range<usize>| {
            assert!(std::ptr::eq(original, &state), "{name}");
            trace.lock().unwrap().push(json!([
                "test",
                units,
                hit.start,
                hit.end,
                original.selection().main().head()
            ]));
            !reject.as_ref().unwrap().contains(&hit.start)
        };
        let options = LiteralQueryOptions {
            ignore_case: row["ignoreCase"] == true,
            whole_word: row["wholeWord"] == true,
            test: reject.as_ref().map(|_| &test as &_),
        };
        let command = match action {
            "findNext" => find_next_with_options(&state, &query, options),
            "findPrevious" => find_previous_with_options(&state, &query, options),
            "replaceNext" => replace_next_with_options(&state, &query, &replacement, options),
            "replaceAll" => replace_all_command_with_options(&state, &query, &replacement, options),
            "selectMatches" => select_matches_with_options(&state, &query, options),
            _ => panic!("unknown command: {action}"),
        }
        .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(
            json!(*trace.lock().unwrap()),
            row["trace"],
            "{name}: candidates"
        );
        assert_eq!(command.is_some(), !row["result"].is_null(), "{name}");
        let Some(command) = command else { continue };
        let scroll = command.scroll_target().map(range);
        assert_eq!(
            command.transaction.scroll_into_view,
            scroll.is_some(),
            "{name}"
        );
        assert_eq!(command.transaction.changes.length(), doc.len(), "{name}");
        let changes = wire(&command.transaction.changes);
        let selected = command.transaction.selection.as_ref().map(selection);
        let tx = command.transaction.apply(&state).unwrap();
        let lines = if action.starts_with("replace") {
            Some(tx.state.text().to_lines())
        } else {
            assert_eq!(tx.state.text(), &doc, "{name}");
            None
        };
        assert_eq!(
            json!({
                "changes": changes, "inverse": wire(&tx.inverse), "lines": lines,
                "selected": selected, "selection": selection(tx.state.selection()),
                "scroll": scroll, "event": command.user_event,
            }),
            row["result"],
            "{name}: transaction"
        );
    }
}
