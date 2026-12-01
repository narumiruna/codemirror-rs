use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    Assoc, ChangeDesc, Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
    LanguageData, Text, Transaction,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionSession, LanguageCompletionSources, ListSource,
        SourceId, SourceResult, StateCompletionSource,
    },
    language_data_provider,
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/autocomplete_configured_sources.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn state(row: &Value, extension: Extension) -> EditorState {
    let source = row["source"].as_str().unwrap();
    let at = source.len();
    let policy = row["separator"]
        .as_str()
        .map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
    EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(at, at)),
        Extension::group([extension, policy]),
    )
    .unwrap()
}

fn capture(result: Option<SourceResult>) -> Value {
    json!(result.map(|result| {
        let options: Vec<_> = result
            .options
            .iter()
            .map(|item| json!([item.label, item.kind, item.insert, item.boost]))
            .collect();
        json!({"from": result.from, "to": result.to, "options": options})
    }))
}

#[test]
fn configured_list_session_queries_use_effective_editor_lines() {
    let source =
        ListSource::new(vec![CompletionItem::new("x\ry"), CompletionItem::new("xq")]).unwrap();
    for row in rows().filter(|row| row["name"].as_str().unwrap().starts_with("explicit")) {
        let state = state(&row, Extension::default());
        let mut session =
            CompletionSession::new(&state, CompletionConfig::default(), [SourceId(1)]);
        assert!(session.start_completion(Duration::ZERO));
        let [query] = session
            .take_queries(session.deadline().unwrap())
            .try_into()
            .unwrap();
        assert_eq!(
            capture(source.complete(&query)),
            row["results"][0],
            "{}",
            row["name"]
        );
        let matched = query
            .match_before("x\\ry")
            .unwrap()
            .map(|matched| json!([matched.range.start, matched.range.end, matched.text]));
        assert_eq!(
            json!(matched),
            row["match"],
            "match before: {}",
            row["name"]
        );
    }
}

const LABELS: &[&str] = &["x\ry", "xq"];

fn data(value: impl std::any::Any + Send + Sync) -> LanguageData {
    LanguageData::default().with("autocomplete", value)
}

fn provider(values: Vec<LanguageData>) -> Extension {
    let values: Vec<_> = values.into_iter().map(Arc::new).collect();
    language_data_provider(move |_, _, side| {
        if side == Assoc::Before {
            values.clone()
        } else {
            Vec::new()
        }
    })
}

fn no_result(_: &EditorState, _: usize, _: bool) -> Option<SourceResult> {
    None
}

type Function = fn(&EditorState, usize, bool) -> Option<SourceResult>;

#[test]
fn configured_sources_follow_positional_precedence_for_mixed_lists_and_callbacks() {
    let options: Arc<[CompletionItem]> = vec![
        CompletionItem {
            kind: Some("keyword".into()),
            insert: Some("answer".into()),
            ..CompletionItem::new("xWord")
        },
        CompletionItem {
            boost: 4,
            ..CompletionItem::new("xOther")
        },
    ]
    .into();
    let direct: StateCompletionSource = Arc::new(|state, at, explicit| {
        assert_eq!(state.text().as_str(), "😀x");
        assert_eq!(at, 5);
        assert!(explicit);
        Some(SourceResult::new(
            at,
            vec![CompletionItem {
                kind: Some("text".into()),
                ..CompletionItem::new("callable")
            }],
        ))
    });
    for row in rows() {
        let name = row["name"].as_str().unwrap();
        let values = match name {
            "no values" => Vec::new(),
            "mixed values" => vec![
                data(options.clone()),
                data(no_result as Function),
                data(direct.clone()),
                data(LABELS),
            ],
            "mixed values reversed" => vec![
                data(LABELS),
                data(direct.clone()),
                data(no_result as Function),
                data(options.clone()),
            ],
            _ => vec![data(LABELS)],
        };
        let state = state(&row, provider(values));
        let mut registry = LanguageCompletionSources::default();
        registry.refresh(&state, state.selection().main().head());
        assert_eq!(
            registry.source_ids().len(),
            row["results"].as_array().unwrap().len()
        );
        let mut session =
            CompletionSession::new(&state, CompletionConfig::default(), registry.source_ids());
        let now = Duration::ZERO;
        if row["explicit"] == true {
            assert_eq!(
                session.start_completion(now),
                registry.source_ids().len() > 0
            );
        } else {
            session
                .update(
                    &state,
                    &ChangeDesc::new(state.text().len(), Vec::new()).unwrap(),
                    false,
                    Some("input.type"),
                    now,
                )
                .unwrap();
        }
        let requests = session
            .deadline()
            .map_or_else(Vec::new, |deadline| session.take_queries(deadline));
        let actual: Vec<_> = requests
            .iter()
            .map(|query| capture(registry.complete(query)))
            .collect();
        assert_eq!(json!(actual), row["results"], "{name}");
    }
}

#[test]
fn registry_preserves_only_retained_source_identity_and_uses_request_snapshots() {
    let slot = Compartment::new();
    let options: Arc<[CompletionItem]> = vec![CompletionItem::new("x")].into();
    let source: StateCompletionSource = Arc::new(|state, at, _| {
        Some(SourceResult::new(
            at,
            vec![CompletionItem::new(state.text().as_str())],
        ))
    });
    let mut state = EditorState::with_extensions(
        "original",
        slot.of(provider(vec![
            data(options.clone()),
            data(source.clone()),
            data(options.clone()),
        ])),
    )
    .unwrap();
    let mut registry = LanguageCompletionSources::default();
    registry.refresh(&state, 0);
    let ids = registry.source_ids().collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    let mut session =
        CompletionSession::new(&state, CompletionConfig::default(), registry.source_ids());
    let now = Duration::ZERO;
    assert!(session.start_completion(now));
    let [list_query, function_query] = session
        .take_queries(session.deadline().unwrap())
        .try_into()
        .unwrap();
    let before = registry.complete(&list_query).unwrap();
    assert!(Arc::ptr_eq(&options, &before.options));
    assert_eq!(
        registry.complete(&function_query).unwrap().options[0].label,
        "original"
    );

    // Rewrap and reorder the same list and function. The row allocations
    // change, but the actual autocomplete values retain identity.
    state
        .update(Transaction::default().with_effects([
            slot.reconfigure(provider(vec![data(source.clone()), data(options.clone())])),
        ]))
        .unwrap();
    state
        .update(state.replace_selection("new ").unwrap())
        .unwrap();
    registry.refresh(&state, state.selection().main().head());
    assert_eq!(registry.source_ids().collect::<Vec<_>>(), [ids[1], ids[0]]);
    assert!(Arc::ptr_eq(
        &before.options,
        &registry.complete(&list_query).unwrap().options
    ));
    assert_eq!(
        registry.complete(&function_query).unwrap().options[0].label,
        "original"
    );

    let equal_list: Arc<[CompletionItem]> = options.to_vec().into();
    state
        .update(
            Transaction::default()
                .with_effects([slot.reconfigure(provider(vec![data(source), data(equal_list)]))]),
        )
        .unwrap();
    registry.refresh(&state, state.selection().main().head());
    let ids_after = registry.source_ids().collect::<Vec<_>>();
    assert_eq!(ids_after[0], ids[1]);
    assert_ne!(ids_after[1], ids[0]);
    assert!(registry.complete(&list_query).is_none());
    session.close();
    assert!(registry.complete(&function_query).is_none());
}

#[test]
fn registry_does_not_query_a_provider_at_a_split_crlf_boundary() {
    let extension = language_data_provider(|_, _, _| panic!("must not query the provider"));
    let state = EditorState::with_extensions("x\r\ny", extension).unwrap();
    let mut registry = LanguageCompletionSources::default();
    registry.refresh(&state, 2);
    assert_eq!(registry.source_ids().len(), 0);
}
