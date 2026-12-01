use std::{ops::Range, time::Duration};

use codemirror_rs::{
    EditorSelection, EditorState, Transaction,
    autocomplete::{
        AutocompleteCommand, CompletionResult, MatchMode, completion_keymap, rank_completions,
        session::{
            CompletionConfig, CompletionItem, CompletionSession, SourceId, SourceResult,
            picked_completion,
        },
    },
    view::keymap::{KeyEvent, KeyModifiers, KeyPlatform, KeySequence, Keymap},
};
use serde_json::Value;

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/autocomplete_enter_apply.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn offset(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn input(row: &Value) -> (EditorState, Range<usize>, CompletionItem, bool) {
    let range = offset(&row["from"])..offset(&row["at"]);
    let mut state = EditorState::new(row["source"].as_str().unwrap());
    state
        .update(
            Transaction::default().with_selection(EditorSelection::single(range.end, range.end)),
        )
        .unwrap();
    let mut item = CompletionItem::new(row["item"]["label"].as_str().unwrap());
    item.display_label = row["item"]["displayLabel"].as_str().map(str::to_owned);
    item.insert = row["item"]["apply"].as_str().map(str::to_owned);
    (state, range, item, row["filter"].as_bool().unwrap())
}

fn assert_pick(mut state: EditorState, transaction: Transaction, row: &Value) {
    assert_eq!(transaction.user_event(), row["userEvent"].as_str(), "{row}");
    assert_eq!(
        Some(transaction.scroll_into_view()),
        row["scroll"].as_bool(),
        "{row}"
    );
    state.update(transaction).unwrap();
    assert_eq!(Some(state.text().as_str()), row["result"].as_str(), "{row}");
    let caret = offset(&row["caret"]);
    assert_eq!(
        state.selection(),
        &EditorSelection::single(caret, caret),
        "{row}"
    );
}

#[test]
fn enter_uses_stock_source_text_and_keeps_the_original_picked_item() {
    let keymap = Keymap::new(KeyPlatform::Linux, completion_keymap()).unwrap();
    for row in fixture() {
        let (state, range, item, filter) = input(&row);
        let mut session =
            CompletionSession::new(&state, CompletionConfig::default(), [SourceId(1)]);
        assert!(session.start_completion(Duration::ZERO));
        let query_time = Duration::from_millis(50);
        let query = session.take_queries(query_time).pop().unwrap();
        let mut result = SourceResult::new(range.start, [item.clone()]);
        result.filter = filter;
        assert!(
            session
                .finish_query(&query, Some(result), query_time)
                .unwrap()
        );
        let now = Duration::from_millis(125);
        let mut transaction = None;
        let key = keymap.dispatch(
            "editor",
            KeyEvent::new("Enter", KeyModifiers::default()),
            now,
            &mut KeySequence::default(),
            |command| {
                assert_eq!(*command, AutocompleteCommand::AcceptCompletion);
                transaction = session.accept_selected(now).unwrap();
                transaction.is_some()
            },
        );
        assert_eq!(Some(key.handled), row["handled"].as_bool(), "{row}");
        let transaction = transaction.unwrap();
        assert_eq!(
            Some(transaction.annotation(picked_completion()) == Some(&item)),
            row["originalItem"].as_bool(),
            "{row}"
        );
        assert_pick(state, transaction, &row);
    }
}

#[test]
fn ranked_text_completion_uses_the_same_insertion_rule() {
    for row in fixture() {
        let (state, range, item, filter) = input(&row);
        let candidates = [item.as_completion()];
        let result = CompletionResult {
            range,
            options: &candidates,
            filter,
        };
        let ranked = rank_completions(state.text(), &[result], MatchMode::Fuzzy).unwrap();
        let transaction = ranked[0].transaction(&state).unwrap();
        assert_pick(state, transaction, &row);
    }
}
