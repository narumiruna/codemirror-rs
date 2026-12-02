use std::{
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
    thread::{self, Thread},
    time::{Duration, Instant},
};

use codemirror_rs::{
    Assoc, EditorSelection, EditorState, Extension, LINE_SEPARATOR, LanguageData, Text,
    autocomplete::session::{
        CompletionConfig, CompletionItem, CompletionSession, LanguageCompletionSources,
    },
    language::markdown::{
        MarkdownCodeLanguages, MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
    },
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, NativeLanguageSupport,
        attached_language_snapshot,
    },
};
use serde_json::{Value, json};

fn load(description: &LanguageDescription) -> Arc<NativeLanguageSupport> {
    struct Notify(Thread);

    impl Wake for Notify {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(Notify(thread::current())));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut future = description.catalog_support_load().unwrap().load();
    loop {
        match Pin::new(&mut future).poll(&mut Context::from_waker(&waker)) {
            Poll::Ready(result) => return result.unwrap(),
            Poll::Pending => {
                let wait = deadline.saturating_duration_since(Instant::now());
                assert!(
                    !wait.is_zero(),
                    "{} did not finish loading",
                    description.name
                );
                thread::park_timeout(wait);
            }
        }
    }
}

fn replay() -> impl Iterator<Item = Value> {
    include_str!("fixtures/language_data_legacy_completions.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn expected_lists() -> BTreeMap<String, Vec<String>> {
    replay()
        .filter_map(|row| {
            Some((
                row["name"].as_str()?.to_owned(),
                serde_json::from_value(row.get("options")?.clone()).unwrap(),
            ))
        })
        .collect()
}

#[test]
fn legacy_catalog_completion_metadata_has_the_stock_labels_in_order() {
    let mut expected = expected_lists();
    let mut differences = Vec::new();
    for entry in LANGUAGES {
        let support = load(entry);
        let Some(_facet) = support.stream_data_facet() else {
            continue;
        };
        let state = EditorState::with_extensions("", support.extension().unwrap()).unwrap();
        let values = state.language_data_at::<&[&str]>("autocomplete", 0, Assoc::After);
        let actual = values.first().copied();
        let expected = expected.remove(entry.name);
        let pinned: Option<Vec<_>> = expected
            .as_ref()
            .map(|labels| labels.iter().map(String::as_str).collect());
        if actual != pinned.as_deref() {
            let a = actual.unwrap_or_default();
            let p = pinned.as_deref().unwrap_or_default();
            let difference = a
                .iter()
                .zip(p)
                .position(|(actual, expected)| actual != expected)
                .unwrap_or_else(|| a.len().min(p.len()));
            differences.push(format!(
                "{}: {} vs {}, first at {difference}: {:?} vs {:?}",
                entry.name,
                a.len(),
                p.len(),
                a.get(difference),
                p.get(difference)
            ));
        }
    }
    assert!(expected.is_empty(), "unloaded lists: {:?}", expected.keys());
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn legacy_stock_completion_uses_one_cached_source_per_mode() {
    for (name, expected) in expected_lists() {
        let entry = LanguageDescription::match_name(LANGUAGES, &name, false).unwrap();
        let support = load(entry);
        let state = EditorState::with_extensions("", support.extension().unwrap()).unwrap();
        let doc = attached_language_snapshot(&state).unwrap();
        assert!(doc.completions(0, false).is_empty(), "{name}");
        let [(index, result)] = doc
            .indexed_completions(0, true)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap_or_else(|rows: Vec<_>| {
                panic!("{name}: expected one source, got {}", rows.len())
            });
        assert_eq!(index, 0);
        assert_eq!((result.from, result.to), (0, None));
        assert!(
            result.options.iter().eq(expected
                .iter()
                .map(
                    |label| codemirror_rs::autocomplete::session::CompletionItem::new(
                        label.clone()
                    )
                )
                .collect::<Vec<_>>()
                .iter()),
            "{name}: labels or metadata differed"
        );
        let next = doc.completions(0, true).pop().unwrap();
        assert!(Arc::ptr_eq(&result.options, &next.options), "{name}");
    }
}

#[test]
fn legacy_completion_ranges_use_host_bytes_in_stock_attachments_and_fences() {
    let stock = expected_lists();
    for row in replay().filter(|row| row.get("result").is_some()) {
        let name = row["name"].as_str().unwrap();
        let entry = LanguageDescription::match_name(LANGUAGES, name, false).unwrap();
        let source = row["source"].as_str().unwrap();
        let at: usize = serde_json::from_value(row["at"].clone()).unwrap();
        let explicit = row["explicit"].as_bool().unwrap();
        let mounted = row["mounted"].as_bool().unwrap();
        let separator = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
        let parser = if mounted {
            markdown_with_parser(
                Default::default(),
                MarkdownParserConfig {
                    code_languages: Some(MarkdownCodeLanguages::Catalog(LANGUAGES.into())),
                    ..Default::default()
                },
            )
        } else {
            load(entry).extension().unwrap()
        };
        let state = EditorState::create_from_text(
            Text::new(source),
            None,
            Extension::group([parser, separator]),
        )
        .unwrap();
        let doc = if mounted {
            markdown_snapshot(&state)
        } else {
            attached_language_snapshot(&state)
        }
        .unwrap();
        let rows: Vec<_> = doc.indexed_completions(at, explicit).collect();
        let label = format!(
            "{name}: {source:?} at {at}, explicit={explicit}, policy={}",
            row["separator"]
        );
        let found = rows.first().map(|(index, result)| {
            assert_eq!(*index, 0, "{label}");
            assert_eq!(
                result
                    .options
                    .iter()
                    .map(|option| option.label.as_str())
                    .collect::<Vec<_>>(),
                stock[name],
                "{label}"
            );
            json!({"from": result.from, "to": result.to})
        });
        assert!(rows.len() <= 1, "{label}");
        assert_eq!(json!(found), row["result"], "{label}");
        assert_eq!(state.text().as_str(), source);
    }
}

#[test]
fn registered_catalog_list_and_configured_list_feed_one_session() {
    let language = load(LanguageDescription::match_name(LANGUAGES, "C#", false).unwrap());
    let configured: Arc<[CompletionItem]> = vec![CompletionItem::new("publisher")].into();
    let configured = language
        .stream_data_facet()
        .unwrap()
        .of(LanguageData::default().with("autocomplete", configured));
    let mut state = EditorState::create_from_text(
        Text::new("😀pub"),
        Some(EditorSelection::single(7, 7)),
        Extension::group([language.extension().unwrap(), configured]),
    )
    .unwrap();
    let mut registry = LanguageCompletionSources::default();
    registry.refresh(&state, state.selection().main().head());
    let config = CompletionConfig {
        interaction_delay: Duration::ZERO,
        ..Default::default()
    };
    let mut session = CompletionSession::new(&state, config, registry.source_ids());
    assert!(session.start_completion(Duration::ZERO));
    let at = session.deadline().unwrap();
    let [custom, stock] = session.take_queries(at).try_into().unwrap();
    let custom_result = registry.complete(&custom).unwrap();
    let stock_result = registry.complete(&stock).unwrap();
    assert_eq!(custom_result.options[0].label, "publisher");
    assert!(
        stock_result
            .options
            .iter()
            .any(|item| item.label == "public")
    );
    assert_eq!((custom_result.from, stock_result.from), (4, 4));
    assert!(
        session
            .finish_query(&custom, Some(custom_result), at)
            .unwrap()
    );
    assert!(
        session
            .finish_query(&stock, Some(stock_result), at)
            .unwrap()
    );
    let pick = session
        .options()
        .unwrap()
        .into_iter()
        .find(|option| option.item.label == "public")
        .unwrap();
    state
        .update(session.accept(pick.id, at).unwrap().unwrap())
        .unwrap();
    assert_eq!(state.text().as_str(), "😀public");
    assert_eq!(state.selection().main().head(), 10);
}
