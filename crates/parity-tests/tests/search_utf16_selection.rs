use std::sync::Arc;

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, Transaction as ByteTransaction,
    utf16::{
        EditorSelection, EditorState, Extension, SelectionRange, StateConfig, Text, TextInput,
        search::{
            HighlightSelectionOptions, SEARCH_REVEAL, SelectionMatchConfig,
            highlight_selection_matches, select_next_occurrence, selection_match_decorations,
            selection_match_extension,
        },
    },
    view::ScrollStrategy,
};
use serde_json::{Value, json};

fn rows(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/search_utf16_selection.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn state(row: &Value) -> Result<EditorState, EditError> {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let ranges: Vec<[usize; 2]> = serde_json::from_value(row["ranges"].clone()).unwrap();
    let selection = EditorSelection::new(
        ranges
            .into_iter()
            .map(|[a, h]| SelectionRange::new(a, h))
            .collect(),
        row["main"].as_u64().unwrap_or_default() as usize,
    )
    .unwrap();
    let separator: Vec<u16> = serde_json::from_value(row["separator"].clone()).unwrap();
    let mut config =
        StateConfig::new(&separator, row["single"] != true).with_read_only(row["readOnly"] == true);
    if let Some(rule) = row["rule"].as_array() {
        let (limit, characters) = (
            rule[0].as_u64().unwrap() as usize,
            serde_json::from_value::<Vec<u16>>(rule[1].clone()).unwrap(),
        );
        let extra: Arc<[u16]> = characters.into();
        config = config.with_word_characters(move |_, pos| (pos < limit).then(|| extra.clone()));
    }
    if let Some(inputs) = row["configs"].as_array() {
        let options = inputs.iter().map(|input| {
            selection_match_extension(SelectionMatchConfig {
                highlight_word_around_cursor: input["highlightWordAroundCursor"].as_bool(),
                min_selection_length: input["minSelectionLength"]
                    .as_u64()
                    .map(|value| value as usize),
                max_matches: input["maxMatches"].as_u64().map(|value| value as usize),
                whole_words: input["wholeWords"].as_bool(),
            })
        });
        let root = Extension::group(std::iter::once(config.into()).chain(options));
        EditorState::new_with_extensions(TextInput::Text(&text), selection, root)
    } else {
        EditorState::new_with_config(TextInput::Text(&text), selection, config)
    }
}

fn selection(value: &EditorSelection) -> Value {
    let ranges = value
        .ranges()
        .iter()
        .map(|range| {
            let assoc = match range.assoc() {
                Some(Assoc::Before) => -1,
                None => 0,
                Some(Assoc::After) => 1,
            };
            json!([
                range.anchor(),
                range.head(),
                assoc,
                range.goal_column(),
                range.bidi_level()
            ])
        })
        .collect::<Vec<_>>();
    json!({"ranges": ranges, "main": value.main_index()})
}

#[test]
fn next_occurrence_matches_pinned_selection_and_scroll() {
    for row in rows("occurrence") {
        let state = state(&row).unwrap();
        let result = select_next_occurrence(&state).unwrap().map(|plan| {
            assert!(plan.changes.is_empty());
            let planned = selection(plan.selection.as_ref().unwrap());
            let tx = plan.apply(&state).unwrap();
            let reveal = tx.effects.iter().find_map(|effect| effect.get(&SEARCH_REVEAL)).map(|target| {
                assert_eq!(target.y, ScrollStrategy::Nearest);
                assert!(target.range.is_empty());
                (target.range.head(), "nearest")
            });
            json!({"planned": planned, "selection": selection(tx.state.selection()), "scroll": reveal,
                "user": tx.annotation(ByteTransaction::user_event_annotation()), "scrollIntoView": tx.scroll_into_view})
        });
        assert_eq!(json!(result), row["result"], "{}", row["name"]);
    }
}

#[test]
fn selection_match_highlights_match_pinned_viewport_windows() {
    for row in rows("marks") {
        let state = state(&row).unwrap();
        let visible: Vec<[usize; 2]> = serde_json::from_value(row["visible"].clone()).unwrap();
        let visible: Vec<_> = visible.into_iter().map(|[from, to]| from..to).collect();
        let input = &row["options"];
        let options = HighlightSelectionOptions {
            highlight_word_around_cursor: input["highlightWordAroundCursor"] == true,
            whole_words: input["wholeWords"] == true,
            max_matches: input["maxMatches"].as_u64().unwrap_or(100) as usize,
            min_selection_length: input["minSelectionLength"].as_u64().unwrap_or(1) as usize,
        };
        let marks = if row["configs"].is_array() {
            selection_match_decorations(&state, &visible)
        } else {
            highlight_selection_matches(&state, &visible, options)
        }
        .unwrap();
        let marks: Vec<_> = marks
            .into_iter()
            .map(|mark| json!({"range": [mark.range.start, mark.range.end], "main": mark.main}))
            .collect();
        assert_eq!(json!(marks), row["marks"], "{}", row["name"]);
    }
}

#[test]
fn conflicting_whole_word_configuration_rejects_state() {
    let row = rows("conflict").next().unwrap();
    assert!(matches!(
        state(&row),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
}
