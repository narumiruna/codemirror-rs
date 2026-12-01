use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        IndentOptions, get_indentation,
        markdown::{
            MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_snapshot,
            markdown_with_parser,
        },
    },
    language_data::{NativeLanguage, json_language},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn check(state: &EditorState, expected: &Value, name: &str) {
    assert_eq!(json!(state.text().as_str()), expected["source"], "{name}");
    assert!(markdown_snapshot(state).is_some());
    let ranges: Vec<_> = json_language()
        .find_regions(state)
        .into_iter()
        .map(|r| [r.start, r.end])
        .collect();
    assert_eq!(json!(ranges), expected["regions"], "{name}");
    for probe in expected["positions"].as_array().unwrap() {
        let at = byte(&probe[0]);
        let indent = get_indentation(state, at, IndentOptions::default(), None).unwrap();
        assert_eq!(json!(indent), probe[1], "{name}: indent at byte {at}");
    }
}

fn configured_parser() -> MarkdownCodeLanguages {
    MarkdownCodeLanguages::Configured {
        resolve: Arc::new(|name| {
            (name == "json").then(|| MarkdownCodeParser::Json(json_language().clone()))
        }),
        fallback: None,
    }
}

fn markdown(code_languages: MarkdownCodeLanguages) -> Extension {
    markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(code_languages),
            ..Default::default()
        },
    )
}

#[test]
fn fenced_json_uses_editor_line_policy_in_original_bytes() {
    let stock = MarkdownCodeLanguages::Resolve(Arc::new(|name| {
        (name == "json").then_some(NativeLanguage::Json)
    }));
    for parser in [markdown(configured_parser()), markdown(stock)] {
        replay(&parser);
    }
}

fn replay(parser: &Extension) {
    for line in include_str!("fixtures/markdown_json_line_policy.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let raw = row["before"]["source"].as_str().unwrap();
        let policy = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.to_owned()));
        let mut state =
            EditorState::with_extensions(raw, Extension::group([parser.clone(), policy])).unwrap();
        let retained = state.clone();
        check(&state, &row["before"], name);
        let at = byte(&row["edit"]);
        let edit = ChangeSet::single(Change::new(at..at + 1, "100")).unwrap();
        state.update(Transaction::new(edit)).unwrap();
        check(&state, &row["after"], name);
        check(&retained, &row["before"], name);
    }
}

#[test]
fn changing_json_fence_line_policy_does_not_reinterpret_retained_snapshots() {
    let rows: Vec<Value> = include_str!("fixtures/markdown_json_line_policy.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let [default, explicit, ..] = rows.as_slice() else {
        panic!("expected both policies")
    };
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(
        default["before"]["source"].as_str().unwrap(),
        Extension::group([markdown(configured_parser()), slot.of(Extension::default())]),
    )
    .unwrap();
    let retained = state.clone();
    state
        .update(
            Transaction::default()
                .with_effects([slot.reconfigure(LINE_SEPARATOR.of("||".to_owned()))]),
        )
        .unwrap();
    check(&state, &explicit["before"], "reconfigured policy");
    check(&retained, &default["before"], "retained default policy");
}
