use std::{
    future::{Future, ready},
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Waker},
    time::Duration,
};

use codemirror_rs::{
    Assoc, Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Transaction,
    autocomplete::session::{CompletionConfig, CompletionSession, LanguageCompletionSources},
    language::{
        css::CssPropertySnapshot,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeLoad, MarkdownCodeSelection, MarkdownParserConfig,
            markdown_with_parser, plan_markdown_refresh,
        },
        sass::SassDialect,
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{LANGUAGES, LanguageDescription, NativeLanguage, StylesheetCompletionSource},
};
use serde_json::{Value, json};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/mounted_stylesheet_sources.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

fn language(row: &Value) -> NativeLanguage {
    match row["name"].as_str().unwrap() {
        "css" => NativeLanguage::Css,
        "less" => NativeLanguage::Less,
        "sass" => NativeLanguage::Sass(SassDialect::Indented),
        "scss" => NativeLanguage::Sass(SassDialect::Scss),
        _ => unreachable!(),
    }
}

fn open(row: &Value, support: Extension) -> EditorState {
    let host = if row["mount"] == "frontmatter" {
        YamlFrontmatterLanguage::new(language(row))
            .state_field(support)
            .extension()
    } else {
        Extension::group([
            markdown_with_parser(
                Default::default(),
                MarkdownParserConfig {
                    code_languages: Some(MarkdownCodeLanguages::Catalog(LANGUAGES.into())),
                    ..Default::default()
                },
            ),
            support,
        ])
    };
    let extension = Extension::group([
        host,
        row["separator"]
            .as_str()
            .map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into())),
    ]);
    EditorState::with_extensions(row["source"].as_str().unwrap(), extension).unwrap()
}

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn checks(state: &EditorState, row: &Value) -> Vec<StylesheetCompletionSource> {
    let at = offset(&row["at"]);
    let outside = offset(&row["outside"]);
    let label = format!(
        "{} {} {} installed={}",
        row["name"], row["mount"], row["separator"], row["installed"]
    );
    let read = |pos| {
        state.language_data_at::<StylesheetCompletionSource>("autocomplete", pos, Assoc::Before)
    };
    let sources = read(at);
    assert_eq!(
        json!(sources.len()),
        row["query"]["count"],
        "{label}: installed sources"
    );
    for pair in sources.windows(2) {
        assert!(Arc::ptr_eq(&pair[0], &pair[1]), "{label}: source identity");
    }
    let results: Vec<_> = sources
        .iter()
        .map(|source| {
            source(state, at, false).map(|result| {
                assert!(result.to.is_none());
                let options: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| (&item.label, &item.kind))
                    .collect();
                json!([result.from, options])
            })
        })
        .collect();
    assert_eq!(
        json!(results),
        row["query"]["results"],
        "{label}: result at {at}"
    );
    assert_eq!(
        json!(state.language_data_at::<&'static str>("wordChars", at, Assoc::Before)),
        row["wordChars"],
        "{label}: metadata"
    );
    assert!(read(outside).is_empty(), "{label}: outside mount");
    assert_eq!(state.text().as_str(), row["source"]);
    for source in &sources {
        let doc = state.text().as_str();
        let split_crlf = doc.find("\r\n").unwrap() + 1;
        let split_utf8 = doc.find('舟').unwrap() + 1;
        for invalid in [outside, split_crlf, split_utf8, doc.len() + 1] {
            assert!(
                source(state, invalid, false).is_none(),
                "{label}: invalid query {invalid}"
            );
        }
    }
    sources
}

#[test]
fn mounted_parser_does_not_install_support_except_default_markdown_css() {
    for row in rows().filter(|row| row["installed"] == false) {
        checks(&open(&row, Extension::default()), &row);
    }
}

#[test]
fn installed_stylesheet_support_uses_mounted_syntax_and_retains_source_identity() {
    let mut known = Vec::new();
    for row in rows().filter(|row| row["installed"] == true) {
        let language = language(&row);
        let support = language.stylesheet_support_extension().unwrap();
        let state = open(&row, support);
        let first = checks(&state, &row)
            .into_iter()
            .next()
            .expect("expected the installed source");
        let kind = language.stylesheet_data_facet().unwrap();
        if let Some((_, stock)) = known.iter().find(|(facet, _)| *facet == kind) {
            assert!(Arc::ptr_eq(stock, &first));
        } else {
            known.push((kind, first));
        }
    }
    assert_eq!(known.len(), 3); // Sass and SCSS share a facet and source.
}

#[test]
fn mounted_style_source_feeds_one_session_and_applies_only_the_mapped_edit() {
    for row in rows().filter(|row| row["installed"] == true) {
        let support = language(&row).stylesheet_support_extension().unwrap();
        let mut state = open(&row, support);
        let at = offset(&row["at"]);
        state
            .set_selection(EditorSelection::single(at, at))
            .unwrap();
        let retained = state.clone();
        let mut registry = LanguageCompletionSources::default();
        registry.refresh(&state, at);
        assert_eq!(registry.source_ids().len(), 1);
        let config = CompletionConfig {
            interaction_delay: Duration::ZERO,
            ..Default::default()
        };
        let mut session = CompletionSession::new(&state, config, registry.source_ids());
        assert!(session.start_completion(Duration::ZERO));
        let deadline = session.deadline().unwrap();
        let [query] = session.take_queries(deadline).try_into().unwrap();
        let result = registry.complete(&query).unwrap();
        let from = offset(&row["query"]["results"][0][0]);
        assert_eq!(result.from, from);
        let expected_label = row["query"]["results"][0][1][0][0].as_str().unwrap();
        assert!(
            session
                .finish_query(&query, Some(result), deadline)
                .unwrap()
        );
        let item = session
            .options()
            .unwrap()
            .into_iter()
            .find(|item| item.item.label == expected_label)
            .unwrap();
        state
            .update(session.accept(item.id, deadline).unwrap().unwrap())
            .unwrap();
        let original = retained.text().as_str();
        assert_eq!(
            state.text().as_str(),
            format!("{}{expected_label}{}", &original[..from], &original[at..])
        );
        assert_eq!(state.selection().main().head(), from + expected_label.len());
        assert_eq!(original, row["source"]);
    }
}

#[test]
fn mounted_style_callback_uses_only_published_deferred_syntax() {
    let row = rows()
        .find(|row| {
            row["installed"] == true
                && row["name"] == "less"
                && row["mount"] == "markdown"
                && row["separator"] == "||"
        })
        .unwrap();
    let lang = NativeLanguage::Less;
    let description = LanguageDescription::match_filename(LANGUAGES, "example.less").unwrap();
    let load = Arc::new(MarkdownCodeLoad::new(description, move |_| {
        ready(Ok(lang.support()))
    }));
    let named = Arc::clone(&load);
    let holder = Compartment::new();
    let host = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Deferred {
                resolve: Arc::new(move |info| {
                    (info == "less").then(|| MarkdownCodeSelection::Load(Arc::clone(&named)))
                }),
                fallback: None,
            }),
            ..Default::default()
        },
    );
    let mut state = EditorState::with_extensions(
        row["source"].as_str().unwrap(),
        Extension::group([
            holder.of(host),
            LINE_SEPARATOR.of("||".into()),
            lang.stylesheet_support_extension().unwrap(),
        ]),
    )
    .unwrap();
    let retained = state.clone();
    let at = offset(&row["at"]);
    let missing = |state: &EditorState| {
        state
            .language_data_at::<StylesheetCompletionSource>("autocomplete", at, Assoc::Before)
            .is_empty()
    };
    assert!(missing(&state));
    assert!(matches!(
        pin!(load.pending_load().unwrap()).poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(_))
    ));
    assert!(missing(&state));
    state
        .update(plan_markdown_refresh(&state).unwrap().unwrap())
        .unwrap();
    let source = checks(&state, &row).remove(0);
    assert!(source(&retained, at, false).is_none());
    state
        .update(Transaction::default().with_effects([holder.reconfigure(Extension::default())]))
        .unwrap();
    assert!(missing(&state));
    assert!(source(&state, at, false).is_none());
}

#[test]
fn mounted_css_property_snapshot_can_change_without_replacing_its_callable() {
    for mount in ["markdown", "frontmatter"] {
        let row = rows()
            .find(|row| row["installed"] == true && row["name"] == "css" && row["mount"] == mount)
            .unwrap();
        let css = NativeLanguage::Css.stylesheet_support_extension().unwrap();
        let properties = Compartment::new();
        let mut state = open(
            &row,
            Extension::group([
                css,
                properties.of(CssPropertySnapshot::from_style_keys(["color"]).extension()),
            ]),
        );
        let old = state.clone();
        let at = state.text().as_str().find("width:").unwrap();
        let source = |state: &EditorState| {
            state
                .language_data_at::<StylesheetCompletionSource>(
                    "autocomplete",
                    at + 1,
                    Assoc::Before,
                )
                .remove(0)
        };
        let first = source(&state);
        state
            .update(Transaction::default().with_effects([
                properties.reconfigure(CssPropertySnapshot::from_style_keys(["width"]).extension()),
            ]))
            .unwrap();
        let second = source(&state);
        assert!(Arc::ptr_eq(&first, &second));
        for (snapshot, label) in [(&old, "color"), (&state, "width")] {
            let result = second(snapshot, at + 1, false).unwrap();
            assert_eq!(result.from, at);
            assert_eq!(result.options.len(), 1);
            assert_eq!(result.options[0].label, label);
        }
    }
}
