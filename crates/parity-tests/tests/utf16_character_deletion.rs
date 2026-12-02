//! Lossless deletion captured by `fixtures/utf16_character_deletion.mjs`.

use std::{num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    Assoc, Transaction,
    commands::{IndentUnit, Indentation},
    language::IndentStyle,
    utf16::{
        EditorSelection, EditorState, PhraseMap, StateConfig, Text, TextInput,
        commands::{
            delete_char_backward, delete_char_backward_strict, delete_char_backward_with,
            delete_char_forward, delete_group_backward, delete_group_forward,
            delete_group_forward_win_logical, delete_to_line_end, delete_to_line_start,
            delete_trailing_whitespace,
        },
        view::ANNOUNCE,
    },
};
use serde_json::{Value, json};

fn position(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn initial_selection(row: &Value) -> EditorSelection {
    let ranges = row["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let assoc = match r[2].as_i64() {
                Some(-1) => Some(Assoc::Before),
                Some(1) => Some(Assoc::After),
                None | Some(0) => None,
                _ => panic!("invalid association"),
            };
            EditorSelection::range(
                position(&r[0]),
                position(&r[1]),
                r[4].as_f64(),
                r[3].as_u64().map(|level| u8::try_from(level).unwrap()),
                assoc,
            )
        })
        .collect();
    EditorSelection::new(ranges, position(&row["main"])).unwrap()
}

fn show(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|r| {
            let assoc = match r.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            json!([
                r.anchor(),
                r.head(),
                assoc,
                r.bidi_level(),
                r.goal_column(),
                r.undirectional(),
            ])
        })
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

fn build_state(row: &Value) -> EditorState {
    let selection = initial_selection(row);
    let separator: Option<Vec<u16>> = serde_json::from_value(row["separator"].clone()).unwrap();
    let mut config = StateConfig::new(separator.as_deref().unwrap_or_default(), true)
        .with_read_only(row["readOnly"] == true);
    if !row["tabSize"].is_null() {
        config = config.with_tab_size(NonZeroUsize::new(position(&row["tabSize"])).unwrap());
    }
    if let Some(word) = row["wordBefore"].as_array() {
        let end = position(&word[0]);
        let units: Vec<u16> = serde_json::from_value(word[1].clone()).unwrap();
        let units: Arc<[u16]> = units.into();
        config = config.with_word_characters(move |_, pos| (pos < end).then(|| units.clone()));
    }
    if !row["phrase"].is_null() {
        let phrase: Vec<u16> = serde_json::from_value(row["phrase"].clone()).unwrap();
        let map = PhraseMap::from([("Selection deleted".encode_utf16().collect(), phrase)]);
        config = config.with_phrases(Arc::new(map));
    }
    if row["raw"].is_null() {
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        EditorState::new_with_config(TextInput::Text(&text), selection, config).unwrap()
    } else {
        let raw: Vec<u16> = serde_json::from_value(row["raw"].clone()).unwrap();
        EditorState::new_with_config(TextInput::Units(&raw), selection, config).unwrap()
    }
}

#[test]
fn unit_deletion_and_announcement_matches_pinned_commands() {
    assert!(std::ptr::eq(
        &*ANNOUNCE,
        &*codemirror_rs::utf16::search::ANNOUNCE
    ));
    for row in include_str!("fixtures/utf16_character_deletion.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let state = build_state(&row);
        assert_eq!(json!(state.text().to_lines()), row["beforeLines"], "{name}");
        for step in row["steps"].as_array().unwrap() {
            let command = step["command"].as_str().unwrap();
            let description = format!("{name}: {command}");
            let plan = match command {
                "backward" if row["unit"].is_null() => delete_char_backward(&state),
                "backward" => {
                    let indent = Indentation {
                        unit: IndentUnit::Configured(
                            IndentStyle::parse(row["unit"].as_str().unwrap()).unwrap(),
                        ),
                        tab_size: state.tab_size(),
                    };
                    delete_char_backward_with(&state, indent)
                }
                "strict" => delete_char_backward_strict(&state),
                "forward" => delete_char_forward(&state),
                "groupBackward" => delete_group_backward(&state),
                "groupForward" => delete_group_forward(&state),
                "groupWindows" => delete_group_forward_win_logical(&state),
                "lineStart" => delete_to_line_start(&state),
                "lineEnd" => delete_to_line_end(&state),
                "trim" => delete_trailing_whitespace(&state),
                _ => panic!("unknown command: {command}"),
            }
            .unwrap();
            let dispatch = &step["dispatch"];
            assert_eq!(plan.is_none(), dispatch.is_null(), "{description}");
            let Some(plan) = plan else { continue };
            assert_eq!(
                serde_json::from_str::<Value>(&plan.changes.to_json()).unwrap(),
                dispatch["changes"],
                "{description}: unit changes"
            );
            assert_eq!(
                json!(plan.selection.is_some()),
                dispatch["explicit"],
                "{description}: explicit selection"
            );
            if let Some(selection) = &plan.selection {
                assert_eq!(
                    show(selection),
                    dispatch["selection"],
                    "{description}: planned selection"
                );
            }
            assert_eq!(plan.scroll_into_view, dispatch["scroll"], "{description}");
            let accepted = state
                .resolve_transaction(&[plan.as_spec()])
                .unwrap()
                .apply(&state)
                .unwrap();
            assert_eq!(
                json!(accepted.annotation(Transaction::user_event_annotation())),
                dispatch["event"],
                "{description}"
            );
            assert_eq!(
                json!(accepted.state.text().to_lines()),
                dispatch["lines"],
                "{description}"
            );
            assert_eq!(
                show(accepted.state.selection()),
                dispatch["selection"],
                "{description}"
            );
            let marks: Vec<_> = accepted
                .effects
                .iter()
                .filter_map(|effect| effect.get(&ANNOUNCE))
                .collect();
            assert_eq!(
                json!(marks),
                dispatch["announce"],
                "{description}: announce"
            );
            let restored = accepted
                .state
                .update(&accepted.inverse, Some(state.selection().clone()))
                .unwrap();
            assert_eq!(restored.state, state, "{description}: lossless inverse");
        }
    }
}
