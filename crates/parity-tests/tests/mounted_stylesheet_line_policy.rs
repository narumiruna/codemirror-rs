use std::{
    future::{Future, ready},
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Waker},
};

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    autocomplete::session::SourceResult,
    language::{
        HighlightSpan, IndentOptions,
        css::css_completion_source,
        fold::foldable_in_state,
        get_indentation,
        less::less_completion_source,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeLoad, MarkdownCodeSelection, MarkdownParserConfig,
            markdown_snapshot, markdown_with_parser, plan_markdown_refresh,
        },
        sass::{SassDialect, sass_completion_source},
        yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    },
    language_data::{LANGUAGES, LanguageDescription, NativeLanguage, NativeSyntax},
};
use serde_json::{Value, json};

fn cases(mount: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/mounted_stylesheet_line_policy.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap())
        .filter(move |row| row["mount"] == mount)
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

fn policy(separator: &Value) -> Extension {
    separator
        .as_str()
        .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()))
}

fn markdown() -> Extension {
    markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Catalog(LANGUAGES.into())),
            ..Default::default()
        },
    )
}

fn offset(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn styles<'a>(spans: impl IntoIterator<Item = HighlightSpan<'a>>) -> Vec<Value> {
    const WATCHED: [&str; 3] = ["lineComment", "blockComment", "string"];
    spans
        .into_iter()
        .filter_map(|span| {
            let tag = span.tags.iter().find(|tag| WATCHED.contains(&tag.name()))?;
            Some(json!([span.range.start, span.range.end, tag.name()]))
        })
        .collect()
}

fn direct_body_completion(doc: &YamlFrontmatterDocument, at: usize) -> Option<SourceResult> {
    let body = doc.body_range();
    let local = at.checked_sub(body.start)?;
    let mut result = match doc.body() {
        NativeSyntax::Css(doc) => css_completion_source(doc, local, false),
        NativeSyntax::Less(doc) => less_completion_source(doc, local, false),
        NativeSyntax::Sass(doc) => sass_completion_source(doc, local, false),
        _ => None,
    }?;
    assert!(result.to.is_none());
    result.from += body.start;
    Some(result)
}

fn check_state(
    state: &EditorState,
    expected: &Value,
    label: &str,
    yaml: Option<&YamlFrontmatterDocument>,
) {
    let lines = expected["lines"].as_array().unwrap();
    let start = offset(&lines.first().unwrap()[0]);
    let end = offset(&lines.last().unwrap()[1]);
    let at = offset(&expected["completion"][0]);
    let (paint, result) = if let Some(doc) = yaml {
        assert_eq!(doc.text(), state.text());
        assert_eq!(doc.body_range().start, start);
        (
            styles(doc.highlights(start..end).unwrap()),
            direct_body_completion(doc, at).unwrap(),
        )
    } else {
        let doc = markdown_snapshot(state).unwrap();
        assert_eq!(doc.text(), state.text());
        let results = doc.completions(at, false);
        let [result] = results.as_slice() else {
            panic!("one source in {label}");
        };
        (styles(doc.highlights(start..end).unwrap()), result.clone())
    };
    assert_eq!(json!(paint), expected["highlights"], "{label}: paint");
    let options: Vec<_> = result
        .options
        .iter()
        .map(|item| (&item.label, &item.kind))
        .collect();
    assert_eq!(
        json!([at, result.from, options]),
        expected["completion"],
        "{label}: completion"
    );
    for line in lines {
        let from = offset(&line[0]);
        let to = offset(&line[1]);
        let fold = foldable_in_state(state, from, to).map(|range| [range.start, range.end]);
        assert_eq!(json!(fold), line[3], "{label}: fold {from}..{to}");
        if from != start {
            let column = get_indentation(state, from, IndentOptions::default(), None).unwrap();
            assert_eq!(json!(column), line[2], "{label}: indent at {from}");
        }
    }
}

fn apply_row(state: &mut EditorState, row: &Value) {
    let edit = &row["edit"];
    let from = offset(&edit[0]);
    let changes = ChangeSet::single(Change::new(
        from..from + offset(&edit[1]),
        edit[2].as_str().unwrap(),
    ))
    .unwrap();
    state.update(Transaction::new(changes)).unwrap();
    assert_eq!(state.text().as_str(), row["edited"]);
}

#[test]
fn contiguous_stylesheet_fences_map_host_lines_and_services() {
    for row in cases("markdown") {
        let label = format!("{} {} markdown", row["name"], row["separator"]);
        let source = row["source"].as_str().unwrap();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([markdown(), policy(&row["separator"])]),
        )
        .unwrap();
        let retained = state.clone();
        check_state(&state, &row["before"], &label, None);
        apply_row(&mut state, &row);
        check_state(&state, &row["after"], &label, None);
        assert_eq!(retained.text().as_str(), source);
        check_state(&retained, &row["before"], &label, None);
    }
}

#[test]
fn stylesheet_frontmatter_bodies_map_host_lines_and_services() {
    for row in cases("frontmatter") {
        let label = format!("{} {} frontmatter", row["name"], row["separator"]);
        let source = row["source"].as_str().unwrap();
        let field = YamlFrontmatterLanguage::new(language(&row)).state_field(Extension::default());
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([field.extension(), policy(&row["separator"])]),
        )
        .unwrap();
        let retained = state.clone();
        let check = |state: &EditorState, expected: &Value| {
            let snapshot = state.context().field(&field).unwrap().unwrap();
            check_state(
                state,
                expected,
                &label,
                Some(snapshot.as_ref().as_ref().unwrap()),
            );
        };
        check(&state, &row["before"]);
        apply_row(&mut state, &row);
        check(&state, &row["after"]);
        assert_eq!(retained.text().as_str(), source);
        check(&retained, &row["before"]);
    }
}

#[test]
fn deferred_stylesheet_fences_publish_services_with_the_retained_line_policy() {
    for row in cases("markdown").filter(|row| row["separator"] == "||") {
        let lang = language(&row);
        let name = row["name"].as_str().unwrap().to_owned();
        let description =
            LanguageDescription::match_filename(LANGUAGES, &format!("example.{name}")).unwrap();
        let load = Arc::new(MarkdownCodeLoad::new(description, move |_| {
            ready(Ok(lang.support()))
        }));
        let named = Arc::clone(&load);
        let host = markdown_with_parser(
            Default::default(),
            MarkdownParserConfig {
                code_languages: Some(MarkdownCodeLanguages::Deferred {
                    resolve: Arc::new(move |info| {
                        (info == name).then(|| MarkdownCodeSelection::Load(Arc::clone(&named)))
                    }),
                    fallback: None,
                }),
                ..Default::default()
            },
        );
        let mut state = EditorState::with_extensions(
            row["source"].as_str().unwrap(),
            Extension::group([host, policy(&row["separator"])]),
        )
        .unwrap();
        let retained = state.clone();
        let at = offset(&row["before"]["completion"][0]);
        let pending = |state: &EditorState| {
            let snapshot = markdown_snapshot(state).unwrap();
            assert_eq!(
                snapshot.language_at(at, codemirror_rs::Assoc::Before),
                Some(NativeLanguage::Markdown)
            );
            assert!(snapshot.completions(at, false).is_empty());
        };
        assert!(plan_markdown_refresh(&state).unwrap().is_none());
        pending(&state);
        let attempt = load.pending_load().unwrap();
        assert!(matches!(
            pin!(attempt).poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(Ok(_))
        ));
        pending(&state);
        state
            .update(plan_markdown_refresh(&state).unwrap().unwrap())
            .unwrap();
        check_state(&state, &row["before"], "published", None);
        assert_eq!(state.text(), retained.text());
        assert_eq!(state.selection(), retained.selection());
        assert!(plan_markdown_refresh(&state).unwrap().is_none());
        pending(&retained);
    }
}

#[test]
fn changing_stylesheet_mount_line_policy_keeps_retained_markdown_snapshot() {
    let cases: Vec<_> = cases("markdown").take(3).collect();
    let source = cases[0]["source"].as_str().unwrap();
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        source,
        Extension::group([markdown(), slot.of(Extension::default())]),
    )
    .unwrap();
    let retained = state.clone();
    let begin = markdown_snapshot(&retained).unwrap();
    let mut explicit = None;
    for row in &cases[1..] {
        state
            .update(
                Transaction::default().with_effects([slot.reconfigure(policy(&row["separator"]))]),
            )
            .unwrap();
        let next = markdown_snapshot(&state).unwrap();
        if let Some(prev) = explicit.replace(next.clone()) {
            assert!(Arc::ptr_eq(&prev, &next));
        } else {
            assert!(!Arc::ptr_eq(&begin, &next));
        }
        check_state(&state, &row["before"], "reconfigured", None);
    }
    check_state(&retained, &cases[0]["before"], "retained", None);
}

#[test]
fn changing_stylesheet_body_line_policy_keeps_retained_header_and_body() {
    let rows: Vec<_> = cases("frontmatter").collect();
    let (groups, remainder) = rows.as_chunks::<3>();
    assert!(remainder.is_empty());
    for cases in groups {
        let source = cases[0]["source"].as_str().unwrap();
        let field =
            YamlFrontmatterLanguage::new(language(&cases[0])).state_field(Extension::default());
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([field.extension(), slot.of(Extension::default())]),
        )
        .unwrap();
        let retained = state.clone();
        let snapshot = |state: &EditorState| state.context().field(&field).unwrap().unwrap();
        let begin = snapshot(&retained);
        let mut explicit = None;
        for row in &cases[1..] {
            state
                .update(
                    Transaction::default()
                        .with_effects([slot.reconfigure(policy(&row["separator"]))]),
                )
                .unwrap();
            let next = snapshot(&state);
            if let Some(prev) = explicit.replace(next.clone()) {
                // Raw wrapper delimiters differ, but the editor mounts do not.
                assert!(!Arc::ptr_eq(&prev, &next));
                let prev = prev.as_ref().as_ref().unwrap();
                let next = next.as_ref().as_ref().unwrap();
                assert!(std::ptr::eq(prev.body(), next.body()));
                assert!(std::ptr::eq(
                    prev.frontmatter().unwrap(),
                    next.frontmatter().unwrap()
                ));
                let body_start = |doc: &YamlFrontmatterDocument| {
                    doc.wrapper_tree()
                        .unwrap()
                        .root()
                        .children()
                        .last()
                        .unwrap()
                        .range()
                        .start
                };
                assert_eq!(body_start(prev) + 1, body_start(next));
            } else {
                assert!(!Arc::ptr_eq(&begin, &next));
            }
            check_state(
                &state,
                &row["before"],
                "reconfigured body",
                Some(next.as_ref().as_ref().unwrap()),
            );
        }
        assert_eq!(retained.text().as_str(), source);
        check_state(
            &retained,
            &cases[0]["before"],
            "retained body",
            Some(begin.as_ref().as_ref().unwrap()),
        );
    }
}
