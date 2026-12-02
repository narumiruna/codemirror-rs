use std::time::Duration;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    SelectionRange, Transaction,
    autocomplete::{
        insert_completion_text,
        session::{CompletionConfig, CompletionItem, CompletionSession, SourceId, SourceResult},
    },
};
use serde_json::{Value, json};

fn replay(apply: impl Fn(&EditorState, &Value) -> Transaction) {
    for row in include_str!("fixtures/autocomplete_insert_separators.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
    {
        let name = row["name"].as_str().unwrap();
        let before = serde_json::from_value::<Vec<[usize; 2]>>(row["before"].clone()).unwrap();
        let selection = EditorSelection::new(
            before
                .into_iter()
                .map(|[anchor, head]| SelectionRange::new(anchor, head))
                .collect(),
            offset(&row["main"]),
        )
        .unwrap();
        let mut extensions = vec![ALLOW_MULTIPLE_SELECTIONS.of(true)];
        if let Some(separator) = row["separator"].as_str() {
            extensions.push(LINE_SEPARATOR.of(separator.into()));
        }
        let mut state = EditorState::create(
            row["doc"].as_str().unwrap(),
            Some(selection),
            Extension::group(extensions),
        )
        .unwrap();
        let transaction = apply(&state, &row);
        let changes: Vec<_> = transaction
            .changes()
            .changes()
            .map(|(range, insert)| json!([range.start, range.end, insert]))
            .collect();
        assert_eq!(json!(changes), row["changes"], "{name}");
        assert_eq!(json!(transaction.user_event()), row["userEvent"], "{name}");
        assert_eq!(
            json!(transaction.scroll_into_view()),
            row["scroll"],
            "{name}"
        );
        state.update(transaction).unwrap();
        let after: Vec<_> = state
            .selection()
            .ranges()
            .iter()
            .map(|range| [range.anchor(), range.head()])
            .collect();
        assert_eq!(json!(state.text().as_str()), row["output"], "{name}");
        assert_eq!(json!(state.text().line_count()), row["lines"], "{name}");
        assert_eq!(
            json!(state.slice_doc(0..state.text().len())),
            row["slice"],
            "{name}"
        );
        assert_eq!(json!(after), row["after"], "{name}");
        assert_eq!(
            json!(state.selection().main_index()),
            row["afterMain"],
            "{name}"
        );
    }
}

fn offset(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

#[test]
fn completion_helper_parses_insertion_before_mapping_selections() {
    replay(|state, row| {
        insert_completion_text(
            state,
            offset(&row["from"])..offset(&row["to"]),
            row["insert"].as_str().unwrap(),
        )
        .unwrap()
    });
}

#[test]
fn stock_session_acceptance_uses_the_state_separator() {
    replay(|state, row| {
        let mut session = CompletionSession::new(state, CompletionConfig::default(), [SourceId(1)]);
        assert!(session.start_completion(Duration::ZERO));
        let now = Duration::from_millis(50);
        let query = session.take_queries(now).pop().unwrap();
        let mut option = CompletionItem::new("café");
        option.insert = Some(row["insert"].as_str().unwrap().into());
        let result = SourceResult::new(offset(&row["from"]), [option]);
        assert!(session.finish_query(&query, Some(result), now).unwrap());
        session
            .accept_selected(Duration::from_millis(125))
            .unwrap()
            .unwrap()
    });
}
