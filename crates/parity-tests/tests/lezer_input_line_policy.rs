use std::sync::Arc;

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    language::markdown::{
        MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_snapshot,
        markdown_with_parser,
    },
    language_data::lezer_language,
    setup::basic_setup,
    view::keymap::KeyPlatform,
};
use serde_json::Value;

fn rows(mounted: bool) -> impl Iterator<Item = Value> {
    include_str!("fixtures/lezer_input_line_policy.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap())
        .filter(move |row| row["mounted"] == mounted)
}

fn editor(row: &Value, extension: Extension) -> EditorState {
    let source = row["source"].as_str().unwrap();
    let head: usize = serde_json::from_value(row["head"].clone()).unwrap();
    let policy = row["separator"]
        .as_str()
        .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into()));
    EditorState::create_from_text(
        Text::new(source),
        Some(EditorSelection::single(head, head)),
        Extension::group([extension, policy]),
    )
    .unwrap()
}

fn check(row: &Value, state: &EditorState, label: &str) {
    let at: usize = serde_json::from_value(row["caret"].clone()).unwrap();
    assert_eq!(
        state.text().as_str(),
        row["result"],
        "{label}: {} {}",
        row["name"],
        row["separator"]
    );
    assert_eq!(
        state.selection().main().head(),
        at,
        "{label}: {} {}",
        row["name"],
        row["separator"]
    );
}

fn root(viewport: bool) {
    let extension = if viewport {
        lezer_language().viewport_extension().unwrap()
    } else {
        lezer_language().extension()
    };
    for row in rows(false) {
        let state = editor(&row, extension.clone());
        let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
        let input = setup
            .view()
            .state()
            .replace_selection(row["insert"].as_str().unwrap())
            .unwrap()
            .with_user_event(row["event"].as_str().unwrap());
        setup.view_mut().update(input, (), |_| (None, ())).unwrap();
        check(
            &row,
            setup.view().state(),
            if viewport { "viewport" } else { "synchronous" },
        );
        assert_eq!(setup.view().undo_depth(), 1);
        assert_eq!(setup.view_mut().undo(), Some(()));
        assert_eq!(setup.view().state().text().as_str(), row["source"]);
    }
}

#[test]
fn synchronous_lezer_input_uses_effective_line_boundaries() {
    root(false);
}

#[test]
fn viewport_lezer_input_uses_effective_line_boundaries() {
    root(true);
}

#[test]
fn lezer_fence_input_reindents_only_inside_a_verified_body() {
    let parser = MarkdownCodeParser::Lezer(lezer_language().clone());
    let named = parser.clone();
    let ext = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |name| (name == "lezer-conf").then(|| named.clone())),
                fallback: None,
            }),
            ..Default::default()
        },
    );
    for row in rows(true) {
        let mut state = editor(&row, ext.clone());
        let retained = state.clone();
        let snapshot = markdown_snapshot(&state).unwrap();
        let regions = lezer_language().find_regions(&state);
        let [body] = regions.as_slice() else {
            panic!("expected one contiguous Lezer mount");
        };
        let input = state
            .replace_selection(row["insert"].as_str().unwrap())
            .unwrap()
            .with_user_event(row["event"].as_str().unwrap());
        let transaction = snapshot
            .reindent_mounted_input(&state, body.clone(), &parser, input)
            .unwrap()
            .unwrap();
        assert!(
            transaction
                .changes()
                .changes()
                .all(|(range, _)| range.start >= body.start && range.end <= body.end)
        );
        assert_eq!(state.text(), retained.text());
        assert_eq!(state.selection(), retained.selection());
        state.update(transaction).unwrap();
        check(&row, &state, "mounted");
    }
}
