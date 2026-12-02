//! Replay Search 6.7.3 announcement effects on lossless unit transactions.

use std::{collections::BTreeMap, sync::Arc};

use codemirror_rs::{
    Assoc,
    utf16::{
        ChangeSet, EditorSelection, EditorState, SelectionRange, StateConfig, Text, TextInput,
        TransactionSpec,
        search::{
            ANNOUNCE, find_next, find_next_regexp, find_previous, find_previous_regexp,
            replace_all_command, replace_all_regexp_command, replace_next, replace_next_regexp,
            select_matches, select_regexp_matches, select_selection_matches,
        },
    },
};
use serde_json::{Value, json};

fn wire(changes: &ChangeSet) -> Vec<Value> {
    changes
        .sections()
        .map(|(size, insert)| match insert {
            None => json!(size),
            Some(insert) => {
                let mut part = vec![json!(size)];
                if !insert.is_empty() {
                    part.extend(insert.to_lines().into_iter().map(|line| json!(line)));
                }
                json!(part)
            }
        })
        .collect()
}

fn range(range: SelectionRange) -> (usize, usize, i8) {
    let assoc = match range.assoc() {
        Some(Assoc::Before) => -1,
        Some(Assoc::After) => 1,
        None => 0,
    };
    (range.anchor(), range.head(), assoc)
}

fn selection(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection.ranges().iter().copied().map(range).collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

#[test]
fn unit_announcements_match_pinned_search() {
    for line in include_str!("fixtures/search_utf16_announcements.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let [anchor, head] = serde_json::from_value(row["before"].clone()).unwrap();
        let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
        let phrases: Vec<BTreeMap<String, Vec<u16>>> =
            serde_json::from_value(row["phrases"].clone()).unwrap();
        let mut config = StateConfig::new(&separator, true).with_read_only(row["readOnly"] == true);
        for map in phrases {
            config = config.with_phrases(Arc::new(
                map.into_iter()
                    .map(|(key, value)| (key.encode_utf16().collect(), value))
                    .collect(),
            ));
        }
        let state = EditorState::new_with_config(
            TextInput::Text(&doc),
            EditorSelection::single(anchor, head),
            config,
        )
        .unwrap();
        let query: Vec<u16> = serde_json::from_value(row["query"].clone()).unwrap();
        let replacement: Vec<u16> = serde_json::from_value(row["replacement"].clone()).unwrap();
        let action = row["action"].as_str().unwrap();
        let command = if row["regexp"] == true {
            match action {
                "findNext" => find_next_regexp(&state, &query, false),
                "findPrevious" => find_previous_regexp(&state, &query, false),
                "replaceNext" => replace_next_regexp(&state, &query, &replacement, false, true),
                "replaceAll" => {
                    replace_all_regexp_command(&state, &query, &replacement, false, true)
                }
                "selectMatches" => select_regexp_matches(&state, &query, false),
                _ => panic!("unknown regex command: {action}"),
            }
            .unwrap_or_else(|error| panic!("{name}: {error:?}"))
        } else {
            match action {
                "findNext" => find_next(&state, &query, false),
                "findPrevious" => find_previous(&state, &query, false),
                "replaceNext" => replace_next(&state, &query, &replacement, false),
                "replaceAll" => replace_all_command(&state, &query, &replacement, false),
                "selectMatches" => select_matches(&state, &query, false),
                "selectSelectionMatches" => select_selection_matches(&state),
                _ => panic!("unknown literal command: {action}"),
            }
            .unwrap_or_else(|error| panic!("{name}: {error:?}"))
        };
        assert_eq!(command.is_some(), !row["result"].is_null(), "{name}");
        let Some(command) = command else { continue };
        let scroll = command.scroll_target().map(range);
        let plan = state
            .resolve_transaction(&[TransactionSpec {
                user_event: Some(command.user_event),
                ..command.transaction.as_spec()
            }])
            .unwrap();
        let changes = wire(&plan.changes);
        let selected = plan.selection.as_ref().map(selection);
        let tx = plan.apply(&state).unwrap();
        assert_eq!(tx.scroll_into_view, scroll.is_some(), "{name}");
        let announce: Vec<_> = tx
            .effects
            .iter()
            .map(|effect| effect.get(&ANNOUNCE).expect("unit search announcement"))
            .collect();
        assert_eq!(
            json!({
                "announce": announce, "changes": changes, "lines": tx.state.text().to_lines(),
                "selected": selected, "selection": selection(tx.state.selection()),
                "scroll": scroll, "event": command.user_event,
            }),
            row["result"],
            "{name}"
        );
    }
}
