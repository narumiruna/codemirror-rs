use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, ConfigurationError, EditError, EditorState, Extension,
    LINE_SEPARATOR, Transaction,
    language::{
        HighlightTag,
        java::JavaTop,
        lezer::{ParseError, style_tags},
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownNodeKind, MarkdownParserConfig,
            markdown_snapshot, markdown_with_parser,
        },
    },
    language_data::{LANGUAGES, NativeLanguage, NativeSyntax, java_language},
};
use serde_json::{Value, json};

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/java_markdown_line_policy.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn extension(name: &str, strict: bool) -> (Extension, MarkdownCodeParser) {
    let mut config = MarkdownParserConfig::default();
    let child = if name.starts_with("configured-") {
        let child = MarkdownCodeParser::Java(
            java_language()
                .configure(Some(JavaTop::ClassContent), Some(strict), None)
                .with_node_props(&[style_tags([(
                    "StringLiteral",
                    vec![HighlightTag::new("atom")],
                )])
                .unwrap()]),
        );
        let named = name == "configured-named";
        let resolved = child.clone();
        config.code_languages = Some(MarkdownCodeLanguages::Configured {
            resolve: Arc::new(move |word| {
                (named && word == "java-members").then(|| resolved.clone())
            }),
            fallback: (!named).then(|| child.clone()),
        });
        child
    } else {
        match name {
            "stock-catalog" => {
                config.code_languages = Some(MarkdownCodeLanguages::Catalog(LANGUAGES.into()))
            }
            "stock-fallback" => config.default_code_language = Some(NativeLanguage::Java),
            _ => panic!("unknown Java fence mode: {name}"),
        }
        MarkdownCodeParser::Native(NativeLanguage::Java)
    };
    (markdown_with_parser(Default::default(), config), child)
}

fn check(state: &EditorState, parser: &MarkdownCodeParser, expected: &Value, case: &str) {
    let snapshot = markdown_snapshot(state).unwrap();
    let NativeSyntax::Markdown(host) = snapshot.syntax() else {
        panic!("expected Markdown syntax: {case}");
    };
    let fence = host
        .root()
        .children()
        .find(|node| node.kind() == MarkdownNodeKind::FencedCode)
        .unwrap();
    assert!(
        snapshot.published_markdown_code_parser(&fence.range()) == Some(parser),
        "{case}: Java parser identity"
    );
    let regions: Vec<_> = java_language()
        .find_regions(state)
        .into_iter()
        .map(|r| [r.start, r.end])
        .collect();
    assert_eq!(
        json!(regions),
        expected["regions"],
        "{case}: Java mount regions"
    );
    let watched = [
        HighlightTag::new("lineComment"),
        HighlightTag::new("string"),
        HighlightTag::new("atom"),
    ];
    let paint: Vec<_> = snapshot
        .highlights(0..state.text().len())
        .unwrap()
        .into_iter()
        .filter_map(|span| {
            let tag = watched.iter().find(|tag| span.tags.contains(tag))?;
            Some(json!([span.range.start, span.range.end, tag.name()]))
        })
        .collect();
    assert_eq!(json!(paint), expected["paint"], "{case}: Java highlights");
}

fn replay(row: &Value, strict: bool) {
    let name = row["name"].as_str().unwrap();
    let separator = row["separator"].as_str();
    let case = format!("{name}, {separator:?}, strict={strict}");
    let (host, child) = extension(name, strict);
    let policy = separator.map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.into()));
    let mut state = EditorState::with_extensions(
        row["source"].as_str().unwrap(),
        Extension::group([host, policy]),
    )
    .unwrap();
    check(&state, &child, &row["before"], &case);
    let retained = state.clone();
    state.update(transaction(&row["edit"])).unwrap();
    assert_eq!(state.text().as_str(), row["edited"], "{case}");
    check(&state, &child, &row["after"], &case);
    check(&retained, &child, &row["before"], &case);
}

fn transaction(edit: &Value) -> Transaction {
    let (from, to, insert): (usize, usize, String) = serde_json::from_value(edit.clone()).unwrap();
    Transaction::new(ChangeSet::single(Change::new(from..to, insert.as_str())).unwrap())
}

#[test]
fn configured_java_fences_use_the_editor_line_policy() {
    for row in fixture().filter(|row| row["name"].as_str().unwrap().starts_with("configured-")) {
        for strict in [false, true] {
            replay(&row, strict);
        }
    }
}

#[test]
fn stock_java_fences_use_the_editor_line_policy() {
    for row in fixture().filter(|row| row["name"].as_str().unwrap().starts_with("stock-")) {
        replay(&row, false);
    }
}

#[test]
fn strict_java_fence_errors_use_original_byte_offsets() {
    for row in fixture().filter(|row| row["name"] == "configured-named") {
        let separator = row["separator"].as_str();
        let case = format!("configured-named, {separator:?}, invalid edit");
        let (host, child) = extension("configured-named", true);
        let policy = separator.map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.into()));
        let source = row["source"].as_str().unwrap();
        let mut state =
            EditorState::with_extensions(source, Extension::group([host, policy])).unwrap();
        let saved = markdown_snapshot(&state).unwrap();
        let strict_edit = &row["strictEdit"];
        let result = state.update(transaction(&strict_edit["edit"]));
        if strict_edit["errorAt"].is_null() {
            result.unwrap();
            check(&state, &child, &strict_edit["after"], &case);
        } else {
            let Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                ParseError::UnexpectedToken { offset, .. },
            ))) = result
            else {
                panic!("{case}: expected a strict syntax error, got {result:?}");
            };
            assert_eq!(json!(offset), strict_edit["errorAt"], "{case}");
            assert_eq!(state.text().as_str(), source, "{case}");
            assert!(
                Arc::ptr_eq(&saved, &markdown_snapshot(&state).unwrap()),
                "{case}"
            );
        }
    }
}

#[test]
fn reconfiguring_java_fence_line_policy_keeps_prior_snapshots() {
    for name in ["configured-named", "stock-catalog"] {
        let row = |separator| {
            fixture()
                .find(|row| row["name"] == name && row["separator"].as_str() == separator)
                .unwrap()
        };
        let default = row(None);
        let explicit = row(Some("||"));
        let (host, child) = extension(name, true);
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            default["source"].as_str().unwrap(),
            Extension::group([host, slot.of(Extension::default())]),
        )
        .unwrap();
        let retained = state.clone();
        let reconfigure = |sep: &str| {
            Transaction::default().with_effects([slot.reconfigure(LINE_SEPARATOR.of(sep.into()))])
        };
        state.update(reconfigure("||")).unwrap();
        check(&state, &child, &explicit["before"], name);
        let saved = markdown_snapshot(&state).unwrap();
        state.update(reconfigure("\n")).unwrap();
        assert!(
            Arc::ptr_eq(&saved, &markdown_snapshot(&state).unwrap()),
            "{name}"
        );
        state.update(reconfigure("")).unwrap();
        check(&state, &child, &default["before"], name);
        check(&retained, &child, &default["before"], name);
    }
}
