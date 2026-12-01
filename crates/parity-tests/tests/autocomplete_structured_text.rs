//! Replay the pinned Node capture in `fixtures/autocomplete_structured_text.mjs`.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use codemirror_rs::{
    Assoc, EditorSelection, EditorState, Extension, LINE_SEPARATOR, LanguageData, Text,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionQuery, CompletionSession,
        LanguageCompletionSources, ListSource, SourceId, SourceResult, StateCompletionSource,
    },
    language_data_provider,
};
use serde_json::{Value, json};

fn run_query<T>(
    state: &EditorState,
    id: SourceId,
    explicit: bool,
    run: impl FnOnce(&CompletionQuery) -> T,
) -> T {
    let mut session = CompletionSession::new(state, CompletionConfig::default(), [id]);
    session.start(explicit, Duration::ZERO);
    let [query] = session
        .take_queries(session.deadline().unwrap())
        .try_into()
        .unwrap();
    run(&query)
}

fn replay(key: &str, run: impl Fn(&EditorState, &Value) -> Value) {
    let mut mismatches = Vec::new();
    for row in include_str!("fixtures/autocomplete_structured_text.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row.get("doc").is_some())
    {
        let at = row["at"].as_u64().unwrap() as usize;
        let selection = Some(EditorSelection::single(at, at));
        let extension = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()));
        let state = if let Some(doc) = row["doc"].as_str() {
            EditorState::create(doc, selection, extension)
        } else {
            let lines: Vec<_> = row["doc"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line.as_str().unwrap())
                .collect();
            EditorState::create_from_text(Text::from_lines(&lines), selection, extension)
        }
        .unwrap();
        assert_eq!(state.text().as_str(), row["source"].as_str().unwrap());
        let actual = run(&state, &row);
        if actual != row[key] {
            mismatches.push(format!(
                "{}: got {actual}, expected {}",
                row["name"], row[key]
            ));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn match_before_uses_structural_line_bounds() {
    replay("match", |state, row| {
        run_query(state, SourceId(1), false, |query| {
            let matched = query
                .match_before(row["pattern"].as_str().unwrap())
                .unwrap();
            json!(matched.map(|m| (m.range.start, m.range.end, m.text)))
        })
    });
}

fn capture(result: Option<SourceResult>) -> Value {
    json!(result.map(|result| {
        let labels: Vec<_> = result.options.iter().map(|item| &item.label).collect();
        json!([result.from, labels])
    }))
}

fn replay_list(complete: impl Fn(&ListSource, &EditorState, bool) -> Option<SourceResult>) {
    replay("list", |state, row| {
        let labels = row["labels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|label| CompletionItem::new(label.as_str().unwrap()))
            .collect::<Vec<_>>();
        let list = ListSource::new(labels).unwrap();
        json!([false, true].map(|explicit| capture(complete(&list, state, explicit))))
    });
}

#[test]
fn complete_from_list_uses_structural_line_bounds() {
    replay_list(|list, state, explicit| {
        run_query(state, SourceId(1), explicit, |query| list.complete(query))
    });
}

#[test]
fn complete_at_uses_structural_line_bounds_without_a_session() {
    replay_list(|list, state, explicit| {
        list.complete_at(state.text(), state.selection().main().head(), explicit)
    });
}

#[test]
fn raw_text_keeps_its_existing_cr_and_crlf_policy() {
    let list = ListSource::new(vec![CompletionItem::new("x\ry")]).unwrap();
    let at = "é x\r".len();
    let state = EditorState::create_from_text(
        Text::new("é x\r\ny"),
        Some(EditorSelection::single(at, at)),
        Extension::default(),
    )
    .unwrap();
    run_query(&state, SourceId(1), true, |query| {
        assert!(query.match_before(r"x\r").unwrap().is_none());
        assert!(list.complete(query).is_none());
        assert!(list.complete_at(state.text(), at, true).is_none());
    });
    for (extension, from, matched) in [
        (Extension::default(), at, None),
        (LINE_SEPARATOR.of("||".into()), "é ".len(), Some("x\ry")),
    ] {
        let end = "é x\ry".len();
        let state = EditorState::create_from_text(
            Text::new("é x\ry"),
            Some(EditorSelection::single(end, end)),
            extension,
        )
        .unwrap();
        run_query(&state, SourceId(1), false, |query| {
            assert_eq!(
                query.match_before(r"x\ry").unwrap().map(|m| m.text),
                matched
            );
            assert_eq!(list.complete(query).unwrap().from, from);
        });
    }
}

#[test]
fn language_sources_receive_the_structural_caret_but_not_a_split_raw_crlf() {
    let source = "é x\r\ny";
    let at = "é x\r".len();
    for (text, accepted) in [
        (Text::new(source), false),
        (Text::from_lines(&["é x\r", "y"]), true),
    ] {
        let callback: StateCompletionSource = Arc::new(move |state, position, explicit| {
            assert_eq!(state.text().as_str(), source);
            assert_eq!(state.text().line_at(position).unwrap().text, "é x\r");
            assert_eq!(position, at);
            assert!(explicit);
            Some(SourceResult::new(position, [CompletionItem::new("result")]))
        });
        let data = Arc::new(LanguageData::default().with("autocomplete", callback));
        let positions = Arc::new(Mutex::new(Vec::new()));
        let seen = positions.clone();
        let provider = language_data_provider(move |_, position, side| {
            seen.lock().unwrap().push((position, side));
            vec![data.clone()]
        });
        let state =
            EditorState::create_from_text(text, Some(EditorSelection::single(at, at)), provider)
                .unwrap();
        let mut registry = LanguageCompletionSources::default();
        registry.refresh(&state, 0);
        let id = registry.source_ids().next().unwrap();
        let from = run_query(&state, id, true, |query| {
            registry.complete(query).map(|r| r.from)
        });
        registry.refresh(&state, at);
        let ids: Vec<_> = registry.source_ids().collect();
        let positions = positions.lock().unwrap().clone();
        let mut expected = vec![(0, Assoc::Before)];
        if accepted {
            expected.push((at, Assoc::Before));
        }
        assert_eq!(
            (from, ids, positions),
            (
                accepted.then_some(at),
                accepted.then_some(id).into_iter().collect::<Vec<_>>(),
                expected
            )
        );
    }
}
