//! Fixed-list source and reuse behavior from pinned `@codemirror/autocomplete` 6.20.4.

use std::time::Duration;

use codemirror_rs::{
    EditorSelection, EditorState, Extension,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionSession, CompletionStatus, ListSource, SourceId,
    },
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/autocomplete_list_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn list(row: &Value) -> ListSource {
    let labels = row["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|label| CompletionItem::new(label.as_str().unwrap()))
        .collect::<Vec<_>>();
    ListSource::new(labels).unwrap()
}

fn state(text: &str, pos: usize) -> EditorState {
    EditorState::create(
        text,
        Some(EditorSelection::single(pos, pos)),
        Extension::default(),
    )
    .unwrap()
}

#[test]
fn fixed_list_prefix_uses_utf16_unit_classes() {
    for row in fixture().filter(|row| row.get("name").is_some()) {
        let doc = row["doc"].as_str().unwrap();
        let at = serde_json::from_value(row["at"].clone()).unwrap();
        let state = state(doc, at);
        let list = list(&row);
        let offsets = [false, true].map(|explicit| {
            let mut session =
                CompletionSession::new(&state, CompletionConfig::default(), [SourceId(1)]);
            session.start(explicit, Duration::ZERO);
            let query = session
                .take_queries(Duration::from_millis(100))
                .pop()
                .unwrap();
            let from = list.complete(&query).map(|result| result.from);
            assert_eq!(
                list.complete_at(state.text(), at, explicit)
                    .map(|result| result.from),
                from,
                "{row}"
            );
            from
        });
        assert_eq!(json!(offsets), row["from"], "{row}");
    }
}

#[test]
fn fixed_list_reuses_the_same_utf16_classes_for_validity() {
    let status = |session: &CompletionSession| match session.status() {
        CompletionStatus::Inactive => None,
        CompletionStatus::Pending => Some("pending"),
        CompletionStatus::Active => Some("active"),
    };
    for row in fixture().filter(|row| row.get("insert").is_some()) {
        let mut state = state("a", 1);
        let mut session =
            CompletionSession::new(&state, CompletionConfig::default(), [SourceId(1)]);
        session.start(true, Duration::ZERO);
        let now = Duration::from_millis(50);
        let query = session.take_queries(now).pop().unwrap();
        let result = list(&row).complete(&query).unwrap();
        assert!(session.finish_query(&query, Some(result), now).unwrap());
        assert_eq!(json!(status(&session)), row["before"], "{row}");

        let transaction = state
            .replace_selection(row["insert"].as_str().unwrap())
            .unwrap();
        let changes = transaction.changes().desc(state.text().len()).unwrap();
        let selection_set = transaction.selection().is_some();
        state.update(transaction).unwrap();
        session
            .update(&state, &changes, selection_set, Some("input.type"), now)
            .unwrap();
        assert_eq!(json!(status(&session)), row["after"], "{row}");
    }
}
