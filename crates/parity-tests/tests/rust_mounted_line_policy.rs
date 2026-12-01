use std::sync::Arc;

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    language::markdown::{
        MarkdownCodeLanguages, MarkdownCodeParser, MarkdownParserConfig, markdown_snapshot,
        markdown_with_parser,
    },
    language_data::{NativeLanguage, rust_language},
};
use serde_json::Value;

#[path = "support/mounted_lr_line_policy.rs"]
mod mounted_lr_line_policy;

const LANGUAGE: NativeLanguage = NativeLanguage::Rust;

#[test]
fn rust_markdown_fences_parse_the_hosts_editor_lines() {
    mounted_lr_line_policy::check_edits(LANGUAGE, "markdown-");
}

#[test]
fn rust_frontmatter_bodies_parse_the_hosts_editor_lines() {
    mounted_lr_line_policy::check_edits(LANGUAGE, "yaml-");
}

#[test]
fn configured_rust_mount_strict_errors_keep_parent_byte_offsets() {
    mounted_lr_line_policy::check_strict_errors(LANGUAGE);
}

#[test]
fn deferred_rust_fence_publishes_with_the_retained_editor_line_policy() {
    mounted_lr_line_policy::check_deferred(LANGUAGE);
}

#[test]
fn rust_mounts_rebuild_on_effective_separator_changes_without_touching_prior_states() {
    mounted_lr_line_policy::check_reconfigure(LANGUAGE);
}

#[test]
fn contiguous_rust_fence_input_uses_the_host_line_policy() {
    let parser = MarkdownCodeParser::Rust(rust_language().clone());
    let named = parser.clone();
    let host = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Configured {
                resolve: Arc::new(move |name| (name == "rust-conf").then(|| named.clone())),
                fallback: None,
            }),
            ..Default::default()
        },
    );
    for line in include_str!("fixtures/rust_mounted_indent_input.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["source"].as_str().unwrap();
        let head = serde_json::from_value(row["head"].clone()).unwrap();
        let policy = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.into()));
        let mut state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(head, head)),
            Extension::group([host.clone(), policy]),
        )
        .unwrap();
        let snapshot = markdown_snapshot(&state).unwrap();
        let regions = rust_language().find_regions(&state);
        let [body] = regions.as_slice() else {
            panic!("expected one contiguous Rust mount")
        };
        let input = state
            .replace_selection(row["insert"].as_str().unwrap())
            .unwrap()
            .with_user_event(row["event"].as_str().unwrap());
        let planned = snapshot
            .reindent_mounted_input(&state, body.clone(), &parser, input)
            .unwrap()
            .unwrap();
        assert!(
            planned
                .changes()
                .changes()
                .all(|(range, _)| body.start <= range.start && range.end <= body.end)
        );
        assert_eq!(state.text().as_str(), source);
        assert_eq!(state.selection().main().head(), head);
        state.update(planned).unwrap();
        assert_eq!(
            state.text().as_str(),
            row["result"],
            "{} {}",
            row["name"],
            row["separator"]
        );
        let caret: usize = serde_json::from_value(row["caret"].clone()).unwrap();
        assert_eq!(state.selection().main().head(), caret);
    }
}
