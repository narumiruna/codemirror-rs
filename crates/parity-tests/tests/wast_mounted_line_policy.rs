use std::{
    future::{Future, ready},
    ops::Range,
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, StateField,
    Transaction,
    language::{
        HighlightSpan, IndentOptions,
        fold::foldable_in_state,
        get_indentation,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeLoad, MarkdownCodeParser, MarkdownCodeSelection,
            MarkdownParserConfig, markdown_snapshot, markdown_with_parser, plan_markdown_refresh,
        },
        yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    },
    language_data::{LANGUAGES, LanguageDescription, NativeLanguage, WastLanguage, wast_language},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn check(
    state: &EditorState,
    field: Option<&StateField<Option<YamlFrontmatterDocument>>>,
    row: &Value,
    label: &str,
) {
    assert_eq!(state.text().as_str(), row["source"], "{label}");
    let host = markdown_snapshot(state);
    let wrapper = field.and_then(|f| state.context().field(f).unwrap());
    let wrapper = wrapper.as_deref().and_then(Option::as_ref);
    let regions: Vec<_> = if let Some(wrapper) = wrapper {
        vec![wrapper.body_range()]
    } else {
        wast_language().find_regions(state)
    };
    assert_eq!(
        json!(
            regions
                .into_iter()
                .map(|r| [r.start, r.end])
                .collect::<Vec<_>>()
        ),
        row["regions"],
        "{label}"
    );
    let tags_at = |span: Range<usize>| -> Vec<String> {
        if let Some(doc) = wrapper {
            doc.highlights(span)
                .unwrap()
                .flat_map(|run| run.tags.iter().map(|tag| tag.name().to_owned()))
                .collect()
        } else {
            host.as_ref()
                .unwrap()
                .highlights(span)
                .unwrap()
                .into_iter()
                .flat_map(|run| run.tags.iter().map(|tag| tag.name().to_owned()))
                .collect()
        }
    };
    for record in row["positions"].as_array().unwrap() {
        let at = byte(&record[0]);
        let tag = match record[1].as_str().unwrap() {
            "Keyword" => "keyword",
            "LineComment" => "lineComment",
            "(" => "paren",
            "Number" => "number",
            other => panic!("unknown tag for {other}"),
        };
        assert_eq!(tags_at(at..at + 1), [tag], "{label}: style at byte {at}");
        assert_eq!(
            json!(get_indentation(state, at, IndentOptions::default(), None).unwrap()),
            record[2],
            "{label}: indent at byte {at}"
        );
    }
    let folds = &row["folds"];
    assert_eq!(
        json!(foldable_in_state(state, byte(&folds[0]), byte(&folds[1])).map(|r| [r.start, r.end])),
        folds[2],
        "{label}: fold"
    );
}

fn setup(
    where_: &str,
    configured: Option<WastLanguage>,
) -> (
    Extension,
    Option<StateField<Option<YamlFrontmatterDocument>>>,
) {
    if where_ == "front matter" {
        let wrapper = configured.map_or_else(
            || YamlFrontmatterLanguage::new(NativeLanguage::Wast),
            YamlFrontmatterLanguage::with_wast,
        );
        let field = wrapper.state_field(Extension::default());
        return (field.extension(), Some(field));
    }
    let code_languages = if let Some(language) = configured {
        MarkdownCodeLanguages::Configured {
            resolve: Arc::new(move |name| {
                (name == "wast").then(|| MarkdownCodeParser::Wast(language.clone()))
            }),
            fallback: None,
        }
    } else {
        MarkdownCodeLanguages::Resolve(Arc::new(|name| {
            (name == "wast").then_some(NativeLanguage::Wast)
        }))
    };
    (
        markdown_with_parser(
            Default::default(),
            MarkdownParserConfig {
                code_languages: Some(code_languages),
                ..Default::default()
            },
        ),
        None,
    )
}

fn physical_crlf_rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/wast_mounted_physical_crlf.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn check_physical_crlf(
    state: &EditorState,
    field: Option<&StateField<Option<YamlFrontmatterDocument>>>,
    expected: &Value,
    label: &str,
) {
    let wrapper = field.and_then(|field| state.context().field(field).unwrap());
    let wrapper = wrapper.as_deref().and_then(Option::as_ref);
    let full = 0..state.text().len();
    fn comments<'a>(spans: impl IntoIterator<Item = HighlightSpan<'a>>) -> Vec<[usize; 2]> {
        spans
            .into_iter()
            .filter_map(|span| {
                span.tags
                    .iter()
                    .any(|tag| tag.name() == "lineComment")
                    .then_some([span.range.start, span.range.end])
            })
            .collect()
    }
    let (comments, regions) = if let Some(wrapper) = wrapper {
        (
            comments(wrapper.highlights(full).unwrap()),
            vec![wrapper.body_range()],
        )
    } else {
        let snapshot = markdown_snapshot(state).unwrap();
        (
            comments(snapshot.highlights(full).unwrap()),
            wast_language().find_regions(state),
        )
    };
    let mut upstream_regions: Vec<[usize; 2]> =
        serde_json::from_value(expected["regions"].clone()).unwrap();
    if wrapper.is_some() {
        // The pinned Body can start at LF inside CRLF. The native wrapper
        // retains the entire delimiter line ending in the header.
        let from = &mut upstream_regions[0][0];
        if state
            .text()
            .as_str()
            .as_bytes()
            .get(from.saturating_sub(1)..*from + 1)
            == Some(b"\r\n")
        {
            *from += 1;
        }
    }
    let regions: Vec<_> = regions
        .into_iter()
        .map(|region| [region.start, region.end])
        .collect();
    assert_eq!(json!(comments), expected["comments"], "{label}: comments");
    assert_eq!(regions, upstream_regions, "{label}: regions");
}

#[test]
fn mounted_wast_comments_use_explicit_lf_even_with_physical_crlf() {
    for row in physical_crlf_rows() {
        let where_ = row["where"].as_str().unwrap();
        for configured in [false, true] {
            let label = format!("{where_} {} configured={configured}", row["separator"]);
            let (extension, field) = setup(
                where_,
                configured.then(|| wast_language().configure(Some(true), None)),
            );
            let policy = row["separator"]
                .as_str()
                .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.to_owned()));
            let mut state = EditorState::with_extensions(
                row["source"].as_str().unwrap(),
                Extension::group([extension, policy]),
            )
            .unwrap();
            let retained = state.clone();
            check_physical_crlf(&state, field.as_ref(), &row["before"], &label);
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(row["edit"].clone()).unwrap();
            state
                .update(Transaction::new(
                    ChangeSet::single(Change::new(from..to, insert)).unwrap(),
                ))
                .unwrap();
            assert_eq!(state.text().as_str(), row["edited"]);
            check_physical_crlf(&state, field.as_ref(), &row["after"], &label);
            check_physical_crlf(&retained, field.as_ref(), &row["before"], &label);
        }
    }
}

#[test]
fn switching_explicit_wast_separators_rebuilds_mounts_without_editing_the_text() {
    for where_ in ["Markdown", "Markdown quote", "front matter"] {
        let rows: Vec<_> = physical_crlf_rows()
            .filter(|row| row["where"] == where_)
            .collect();
        let (extension, field) = setup(where_, None);
        let slot = Compartment::new();
        let raw = rows[0]["source"].as_str().unwrap();
        let mut state = EditorState::with_extensions(
            raw,
            Extension::group([extension, slot.of(LINE_SEPARATOR.of("\r\n".into()))]),
        )
        .unwrap();
        let retained = state.clone();
        for row in [&rows[1], &rows[2]] {
            let separator = row["separator"].as_str().unwrap();
            state
                .update(
                    Transaction::default()
                        .with_effects([slot.reconfigure(LINE_SEPARATOR.of(separator.to_owned()))]),
                )
                .unwrap();
            assert_eq!(state.text().as_str(), raw);
            check_physical_crlf(&state, field.as_ref(), &row["before"], where_);
        }
        check_physical_crlf(&retained, field.as_ref(), &rows[2]["before"], where_);
    }
}

#[test]
fn deferred_wast_publishes_physical_crlf_offsets_under_explicit_lf() {
    let row = physical_crlf_rows()
        .find(|row| row["where"] == "Markdown quote" && row["separator"] == "\n")
        .unwrap();
    let description = LanguageDescription::match_filename(LANGUAGES, "example.wast").unwrap();
    let load = Arc::new(MarkdownCodeLoad::new(description, |_| {
        ready(Ok(NativeLanguage::Wast.support()))
    }));
    let named = Arc::clone(&load);
    let extension = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Deferred {
                resolve: Arc::new(move |info| {
                    (info == "wast").then(|| MarkdownCodeSelection::Load(Arc::clone(&named)))
                }),
                fallback: None,
            }),
            ..Default::default()
        },
    );
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        row["source"].as_str().unwrap(),
        Extension::group([extension, slot.of(LINE_SEPARATOR.of("\r\n".into()))]),
    )
    .unwrap();
    let retained = state.clone();
    state
        .update(
            Transaction::default().with_effects([slot.reconfigure(LINE_SEPARATOR.of("\n".into()))]),
        )
        .unwrap();
    assert!(Arc::ptr_eq(
        &markdown_snapshot(&retained).unwrap(),
        &markdown_snapshot(&state).unwrap()
    ));
    assert!(matches!(
        pin!(load.pending_load().unwrap()).poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(_))
    ));
    assert!(wast_language().find_regions(&state).is_empty());
    state
        .update(plan_markdown_refresh(&state).unwrap().unwrap())
        .unwrap();
    check_physical_crlf(&state, None, &row["before"], "published deferred WAST");
    assert!(wast_language().find_regions(&retained).is_empty());
}

#[test]
fn an_edit_can_add_wast_after_a_separator_change_that_kept_the_markdown_snapshot() {
    let row = physical_crlf_rows()
        .find(|row| row["where"] == "Markdown" && row["separator"] == "\n")
        .unwrap();
    let raw = row["source"]
        .as_str()
        .unwrap()
        .replace("```wast", "```none");
    let (extension, _) = setup("Markdown", None);
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        &raw,
        Extension::group([extension, slot.of(LINE_SEPARATOR.of("\r\n".into()))]),
    )
    .unwrap();
    let old = markdown_snapshot(&state).unwrap();
    state
        .update(
            Transaction::default().with_effects([slot.reconfigure(LINE_SEPARATOR.of("\n".into()))]),
        )
        .unwrap();
    assert!(Arc::ptr_eq(&old, &markdown_snapshot(&state).unwrap()));
    let at = raw.find("none").unwrap();
    state
        .update(Transaction::new(
            ChangeSet::single(Change::new(at..at + 4, "wast")).unwrap(),
        ))
        .unwrap();
    check_physical_crlf(
        &state,
        None,
        &row["before"],
        "first WAST mount after reconfiguration",
    );
}

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/wast_mounted_line_policy.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn mounted_wast_keeps_lone_cr_as_content_with_an_explicit_separator() {
    for row in rows() {
        let label = row["name"].as_str().unwrap();
        for configured in [false, true] {
            let (extension, field) = setup(
                row["where"].as_str().unwrap(),
                configured.then(|| wast_language().clone()),
            );
            let policy = row["separator"]
                .as_str()
                .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.to_owned()));
            let mut state = EditorState::with_extensions(
                row["before"]["source"].as_str().unwrap(),
                Extension::group([extension, policy]),
            )
            .unwrap();
            let retained = state.clone();
            check(&state, field.as_ref(), &row["before"], label);
            let at = byte(&row["edit"]);
            let changes = ChangeSet::single(Change::new(at..at + 1, "17")).unwrap();
            state.update(Transaction::new(changes)).unwrap();
            check(&state, field.as_ref(), &row["after"], label);
            check(&retained, field.as_ref(), &row["before"], label);
        }
    }
}

#[test]
fn reconfiguring_the_host_line_policy_reparses_the_current_mount_only() {
    for where_ in ["Markdown", "front matter"] {
        let (extension, field) = setup(where_, Some(wast_language().clone()));
        let before = rows()
            .find(|r| r["where"] == where_ && r["separator"].is_null())
            .unwrap();
        let after = rows()
            .find(|r| r["where"] == where_ && r["separator"] == "\r\n")
            .unwrap();
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            before["before"]["source"].as_str().unwrap(),
            Extension::group([extension, slot.of(Extension::default())]),
        )
        .unwrap();
        let retained = state.clone();
        state
            .update(
                Transaction::default()
                    .with_effects([slot.reconfigure(LINE_SEPARATOR.of("\r\n".to_owned()))]),
            )
            .unwrap();
        check(&state, field.as_ref(), &after["before"], where_);
        check(&retained, field.as_ref(), &before["before"], where_);
    }
}

#[test]
fn strict_mounted_wast_rejects_a_policy_change_that_hides_the_closer() {
    for (where_, source) in [
        ("Markdown", "```wast\n(module ;; note\r  )\n```\n"),
        ("front matter", "---\nname: 猫\n---\n(module ;; note\r  )\n"),
    ] {
        let (extension, _) = setup(where_, Some(wast_language().configure(Some(true), None)));
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([extension, slot.of(Extension::default())]),
        )
        .unwrap();
        let previous = state.clone();
        let result = state.update(
            Transaction::default()
                .with_effects([slot.reconfigure(LINE_SEPARATOR.of("\n".to_owned()))]),
        );
        assert!(result.is_err(), "{where_}");
        assert_eq!(state.text(), previous.text());
        assert_eq!(state.selection(), previous.selection());
        assert!(state.context().facet(&LINE_SEPARATOR).unwrap().is_none());
    }
}
