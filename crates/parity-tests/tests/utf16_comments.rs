use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc, EditError, Precedence, Transaction,
    utf16::{
        ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        commands::{
            CommentMode, CommentStyle, CommentTokens, comment_tokens, comment_with_language_data,
        },
    },
};
use serde_json::{Value, json};

fn at(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn show(selection: &EditorSelection) -> Value {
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
                range.goal_column(),
                range.undirectional(),
            ])
        })
        .collect();
    json!({"main": selection.main_index(), "ranges":ranges})
}

fn make_state(row: &Value, log: &Arc<Mutex<Vec<Value>>>) -> EditorState {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let separator: Vec<_> = row["separator"]
        .as_str()
        .unwrap_or("")
        .encode_utf16()
        .collect();
    let config = StateConfig::new(&separator, true).with_read_only(row["readOnly"] == true);
    let mut extensions = vec![config.into()];
    for provider in row["providers"].as_array().unwrap() {
        let id = provider["id"].as_str().unwrap().to_owned();
        let limit = provider["before"].as_u64().map(|limit| limit as usize);
        let log = log.clone();
        let tokens = Arc::new(CommentTokens {
            line: serde_json::from_value(provider["line"].clone()).unwrap(),
            block: serde_json::from_value(provider["block"].clone()).unwrap(),
        });
        let ext = comment_tokens(move |_, pos| {
            log.lock().unwrap().push(json!([id, pos]));
            limit
                .is_none_or(|limit| pos < limit)
                .then(|| tokens.clone())
        });
        extensions.push(if provider["prec"] == "high" {
            ext.with_precedence(Precedence::High)
        } else {
            ext
        });
    }
    let ranges = row["before"]["ranges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|range| {
            EditorSelection::range(
                at(&range[0]),
                at(&range[1]),
                Some(10.5),
                Some(2),
                Some(Assoc::Before),
            )
        })
        .collect();
    let selection = EditorSelection::new(ranges, at(&row["before"]["main"])).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        selection,
        Extension::group(extensions),
    )
    .unwrap()
}

#[test]
fn unit_comment_commands_match_pinned_state_and_provider_order() {
    use CommentMode::{Comment, Toggle, Uncomment};
    use CommentStyle::{Block, BlockByLine, Line, PreferLine};
    for line in include_str!("fixtures/utf16_comments.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut state = make_state(&row, &log);
        assert_eq!(
            show(state.selection()),
            row["before"],
            "{name}: initial selection"
        );
        for step in row["steps"].as_array().unwrap() {
            let command = step["command"].as_str().unwrap();
            let (mode, style) = match command {
                "toggleComment" => (Toggle, PreferLine),
                "toggleLineComment" => (Toggle, Line),
                "toggleBlockCommentByLine" => (Toggle, BlockByLine),
                "toggleBlockComment" => (Toggle, Block),
                "lineComment" => (Comment, Line),
                "blockComment" => (Comment, Block),
                "lineUncomment" => (Uncomment, Line),
                "blockUncomment" => (Uncomment, Block),
                _ => panic!("unknown command: {command}"),
            };
            let result = comment_with_language_data(&state, mode, style);
            assert_eq!(
                json!(std::mem::take(&mut *log.lock().unwrap())),
                step["calls"],
                "{name}: {command} providers"
            );
            if step["error"] == true {
                assert!(
                    matches!(result, Err(EditError::InvalidRange)),
                    "{name}: {command} {result:?}"
                );
                continue;
            }
            let plan = result.unwrap_or_else(|error| panic!("{name}: {command} {error:?}"));
            let expected = &step["after"];
            assert_eq!(
                plan.is_none(),
                expected.is_null(),
                "{name}: {command} handled"
            );
            let Some(plan) = plan else { continue };
            let decode = |key| ChangeSet::from_json(expected[key].as_str().unwrap()).unwrap();
            assert_eq!(plan.changes, decode("changes"), "{name}: {command} changes");
            assert_eq!(
                json!(plan.selection.is_some()),
                expected["explicit"],
                "{name}: {command} explicit selection"
            );
            let tx = state
                .resolve_transaction(&[plan.as_spec()])
                .unwrap()
                .apply(&state)
                .unwrap();
            assert_eq!(tx.inverse, decode("inverse"), "{name}: {command} inverse");
            assert_eq!(
                tx.inverse.apply(tx.state.text()).unwrap(),
                *state.text(),
                "{name}: {command} restored text"
            );
            assert_eq!(
                json!(tx.state.text().to_lines()),
                expected["lines"],
                "{name}: {command} stored lines"
            );
            assert_eq!(
                show(tx.state.selection()),
                expected["selection"],
                "{name}: {command} selection"
            );
            assert_eq!(
                json!(tx.annotation(Transaction::user_event_annotation())),
                expected["event"],
                "{name}: {command} event"
            );
            assert_eq!(
                json!(tx.scroll_into_view),
                expected["scroll"],
                "{name}: {command} reveal"
            );
            state = tx.state;
        }
    }
}
